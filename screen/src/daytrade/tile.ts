import { get, errorOf, getWithin, READ_MS } from "../api";
import { h, clear, fold, note, num, hint } from "../ui";
import { feeLines } from "../feeline";
import { chartView, type AlpacaStatus, type ChartView, type PriceMark, type SchwabStatus, type WebullStatus } from "../chart";
import { readFresh, sidePrice, QUOTE_FRESH_MS } from "../freshquote";
import { attachTicketGuards, type TicketGuardCtl } from "../ticketguard";
import { CancelCells } from "../cancelcells";
import { wantOf as alpacaWant, SESSION_HELP, WHOLE_ONLY, HOURS_MOVED, NOT_CHECKED, type SizeUnit } from "../pages/alpacaticket";
import { wantOf as webullWant, readWebullLiveQuote } from "../pages/webullticket";
import { webullName } from "../webullname";
import { PART_MARKET, PART_STAYS, PART_WAITS, cutQty } from "../stageorder";
import { hides, loadShown, onShown, shownNow, webullKey } from "../acctshown";
import { onAccounts, type Acct } from "../money";
import { money } from "../fmt";
import { haltNote } from "../haltlines";
import { haltBadge } from "../halts";
import { getServerPhase, workingOrderSessionForPhase, detectInstrumentKind } from "../tradinghours";
import { applyQuasiMarkDrag, buildQuasiMarks, cancelQuasiMark, computeQuickSellQty, fmtMarkPx, fmtMarkQty, fmtSignedDollar } from "../chartOrders";
import { QUASI_EVENT, upsertQuasiRule, type StopMode, type TargetMode } from "../quasistops";
import type { ExitPlace, ExitPlan, ExitRow } from "../exitapi";
import { attachExitRow, BROWSER_ONLY, exitReads, EXITS_OFF_LINE, factLines, openRow, planOf, type ExitRowCtl } from "../exitrow";
import { accountWords as rowAccount, exitList, protectPanel, rowPrices, sellElsewhere } from "../exitlist";
import { attachExitLines } from "../exitlines";
import { escUsed } from "../fullchart";
import { say as sayOnce } from "../notices";
import { addAbout, addButton } from "../picks";
import { recordAbout, recordDot } from "../record";
import { quoteHeader } from "../quoteHeader";
import { stockAt } from "../stockmenu";
import { orderText } from "../ticketclear";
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
  switchAnswer,
  switchRead,
  cancelPost,
  onPage,
  actionButtonOk,
  mayBeOut,
  PREVIEW_UNUSABLE,
  ARM_UNUSABLE,
  END_WAIT_MS,
  UNCONFIRMED,
  HELD_ENDED,
  WAIT_WHOLE,
  SIGNED_OUT,
  sameAccount,
  type OrderReq,
  type HeldReq,
} from "../orderreq";
import { BUCKETS, bucketOf, follow, readNow, heldOf, workingOf, subAccounts, maskedOf, resolvedOf, lastGoodOf, lastGoodAt, readAtOf, actable, freshOf, lapsesOf, cancelOffered, switchLost as revokeReads, UNIT_WORD, type Bucket, type BucketId, type Held, type OrderType, type Working, UNIT_SAYS, sharesFor } from "./buckets";

export type ChartSize = "1m" | "5m" | "15m" | "1h" | "1D";
/** How far back each bar size opens. */
const RANGE_OF = { "1m": "1D", "5m": "1D", "15m": "5D", "1h": "1M", "1D": "1Y" } as const satisfies Record<ChartSize, string>;

export interface TileKept {
  symbol: string;
  bucket: BucketId | "";
  account: string;
  unit: SizeUnit;
  type: OrderType;
  session: string;
  size: string;
  /** The account the size was set in, as "bucket|account id"; another account, or none known, empties it. */
  sizeAt: string;
  chart: ChartSize;
  chartSource?: "schwab" | "webull" | "alpaca" | "moomoo" | "ibkr";
}

export const emptyTile = (): TileKept => ({ symbol: "", bucket: "", account: "", unit: "shares", type: "limit", session: "regular", size: "", sizeAt: "", chart: "1m" });

const UNITS: SizeUnit[] = ["shares", "dollars", "percent"];
const SESSIONS = ["regular", "extended", "overnight"];
const CHART_SOURCES = ["schwab", "webull", "alpaca", "moomoo", "ibkr"] as const;

const TILE_SIZES: readonly ChartSize[] = ["1m", "5m"];

/** A kept tile as read back, with every field one the tile knows. */
export const checkTile = (t: any): TileKept => checkTileOf(TILE_SIZES, t);

/** The same, for a tile that offers these bar sizes. */
export function checkTileOf(sizes: readonly ChartSize[], t: any): TileKept {
  const e = emptyTile();
  if (!t || typeof t !== "object") return e;
  const str = (v: unknown) => (typeof v === "string" ? v : "");
  const b = bucketOf(str(t.bucket));
  const symbol = str(t.symbol).trim().toUpperCase();
  const unit: SizeUnit = UNITS.includes(t.unit) ? t.unit : e.unit;
  const type: OrderType = t.type === "market" || t.type === "limit" ? t.type : e.type;
  const size = !b || !b.units.includes(unit) ? "" : /^\d{0,12}(\.\d{0,9})?$/.test(str(t.size)) ? str(t.size) : "";
  const chartSource = CHART_SOURCES.includes(t.chartSource) ? t.chartSource : undefined;
  return {
    symbol: SYMBOL_RE.test(symbol) ? symbol : "",
    bucket: b ? b.id : "",
    account: b ? str(t.account).slice(0, 64) : "",
    unit: b && !b.units.includes(unit) ? b.starts : unit,
    type: b && !b.types.includes(type) ? b.types[0] : type,
    session: SESSIONS.includes(t.session) ? t.session : "regular",
    size,
    sizeAt: size ? str(t.sizeAt).slice(0, 128) : "",
    chart: sizes.includes(t.chart) ? t.chart : "1m",
    ...(chartSource ? { chartSource } : {}),
  };
}

export const QUOTE_MS = 2000;
export { QUOTE_FRESH_MS };
const QUOTE_WAIT_MS = 4000;
export const CENT = 0.01;

export interface TileBalanceSnap {
  key: string;
  /** Its key in the accounts list; null while that is not known. */
  account: string | null;
  broker: string;
  live: boolean;
  label: string;
  buyingPower: number | null;
  cash: number | null;
  equity: number | null;
  dayPnl: number | null;
  stale: boolean;
  src: string;
}

export interface TileOpts {
  index: number;
  /** Which window's layout the tile is in: the sizer's Risk $ and offset are kept apart per window. */
  where?: string;
  kept: TileKept;
  /** On a phone: the order area is a sheet, shut until asked for. */
  sheet?: boolean;
  chartSizes?: readonly ChartSize[];
  /** The sheet was opened or shut; ended: what shutting it ended, in words that are out of sight in it now. */
  onSheet?: (open: boolean, ended?: string) => void;
  /** The quote was read, or its words changed. */
  onQuote?: (q: { last: number | null; pct: number | null; old: boolean } | null) => void;
  open: () => BucketId[];
  /** Accounts whose switch could not be read yet. */
  unread?: () => BucketId[];
  schwab: () => Promise<SchwabStatus>;
  webull?: () => Promise<WebullStatus | undefined>;
  moomoo?: () => Promise<WebullStatus | undefined>;
  alpaca?: () => Promise<AlpacaStatus | undefined>;
  save: (k: TileKept) => void;
  /** Read before each Preview: null while the screen is on, else why not. */
  gate: () => Promise<string | null>;
  /** A live check read this account's switch as anything but on: every tile on it ends what it holds until it is read as on again. */
  notOn?: (b: BucketId) => void;
  onFocus?: () => void;
  onSymbolChange?: (sym: string) => void;
  onBalance?: (snap: TileBalanceSnap | null) => void;
  onToggleFloat?: () => void;
  onToggleBig?: () => void;
  onMoveOrder?: (delta: -1 | 1) => void;
  onAssignGroup?: (dockId: string | null) => void;
  onCreateGroup?: () => void;
  getGroups?: () => { id: string; name: string; color: string }[];
}

export interface Tile {
  el: HTMLElement;
  setSymbol(s: string): void;
  symbol(): string;
  setGroupBadge(badge: { id: string; name: string; color: string; active: boolean } | null): void;
  setFloating(floating: boolean): void;
  /** The chart fills the window and the order area is short. */
  setBig(big: boolean): void;
  /** Opens a phone's order sheet for a side, with words to say in it, or shuts it: shut, it holds no Preview, and a Send on its way keeps it open. Gives whether it is open. */
  showOrder(open: boolean, side?: Side, why?: string): boolean;
  /** The side a phone's open order sheet is for; null while it is shut. */
  side(): Side | null;
  /** Shows the chart's whole range again. */
  fitChart(): void;
  /** A Preview is held, or its answer or a Send is awaited: nothing around its buttons may move. */
  inPlay(): boolean;
  /** A Preview is held or asked for, or was ended and only the tile's own words say so: what takes the tile's place says it is ended. */
  previewed(): boolean;
  getDragHandle(): HTMLElement;
  kept(): TileKept;
  /** A Send on its way, in words, or null. */
  sending(): string | null;
  /** Ends what it holds: the switch of the screen could not be read. */
  drop(why: string): void;
  /** Looked at again: an account no longer read as on ends what it holds. */
  check(): void;
  /** Another account was switched on or off: the list of accounts is drawn again, and nothing else changes. */
  listAccounts(): void;
  /** For good; a Send on its way is said above the page in these words. */
  dispose(why?: string): void;
}

export type Side = "buy" | "sell";

/** A tile's Preview: its request, and the tile's bucket and account as they were at the tap. */
interface TileReq extends OrderReq {
  readonly bucket: BucketId;
  readonly key: string;
  readonly symbol: string;
  /** Why it goes without the usual stop, or null. */
  readonly without: string | null;
}
type TileHeld = HeldReq & TileReq & { readonly holdSecs: number };

export { END_WAIT_MS, UNCONFIRMED };
export const READING = "Reading the account: preview again in a moment.";
/** The view is not one to act on: not read now, off, or its switch not read. */
export const NOT_NOW = "The account is not read as on right now: what was previewed is ended. Preview again once it is.";
/** Protect asked for while the account is not one to act in. */
const NOT_READ_NOW = "The account is not read as on right now: try again in a moment.";
export const SELL_TYPED = "SELL: type the shares to sell; the sized shares are for a BUY.";
/** Where a lost Send is read back from: the tile's own rows, the ticket page and the broker's app. */
export const mayBeOutAt = (b: Bucket) => mayBeOut(`the ${b.name} orders (this tile, and the ticket page F3${b.live ? " with LIVE picked" : ""})`);
export const MAY_BE_OUT = "The answer to Send was lost: the order may be out.";
export const CHANGED = "Changed: preview again.";
export const NOT_READ = PREVIEW_UNUSABLE;
export const NOT_ARMED = ARM_UNUSABLE;
export const RESIZED = "The sized shares changed: the size shown is the new one. Preview again.";
export const REPRICED = "The limit followed the quote: the price shown is the new one. Preview again.";
export const PRICE_GONE = "No fresh price now, so the limit that followed it is empty: nothing was previewed. Type a limit, or wait for a price.";
export const PRICE_OLD = "The quote its price or size came from is no longer fresh: nothing was previewed. Preview again.";
/** Its order sheet was shut with a Preview held or asked for, and in the last check before a Send. */
export const CLOSED = "The order form was closed: what was previewed is ended and was not sent.";
export const CLOSED_CHECKING = "The order form was closed before the order was sent: nothing was sent.";
/** Its page was left with a Preview held in its order sheet. */
export const LEFT = "The page was left: what was previewed is ended and was not sent.";
/** What a Preview asked for came to when it is not held here: a notice above the page has its answer. */
export const PREVIEW_OVER = "This Preview is ended: nothing was sent. Preview again.";
/** The session ended while an answer was awaited. */
export const SIGNED_OUT_PREVIEW = "Signed out: this Preview is ended. Preview again.";
export const SIGNED_OUT_SEND = "Signed out with a Send on its way: its answer shows at the top of the page. Check the broker too.";
/** Its order area was taken off the page by something other than the tile. */
export const TOUCHED = "This tile was changed outside itself: it sends nothing more. Reload the page.";

const SYMBOL_RE = /^[A-Z][A-Z0-9.\-]{0,11}$/;
const f2 = (x: number) => x.toFixed(2);
const fPx = (x: number) => (x < 1 && Math.abs(x * 100 - Math.round(x * 100)) > 1e-6 ? x.toFixed(4) : f2(x));
const signed = (x: number, d = 2) => `${x >= 0 ? "+" : "−"}${Math.abs(x).toFixed(d)}`;
const qtyText = (x: number) => String(Math.round(x * 10000) / 10000);

/** The places of a share each ticket takes. */
export const PLACES: Record<Bucket["broker"], number> = { alpaca: 9, webull: 5 };

/** A Webull sale takes a fraction only up to 1 share, an Alpaca one only in regular hours. */
export function closeQty(b: Bucket, free: number | string, outside = false): { qty: string; left: string | null } {
  const text = cutQty(typeof free === "number" ? free.toFixed(12) : free, PLACES[b.broker]);
  const [whole, frac] = text.split(".");
  if (frac && (b.broker === "webull" ? Number(whole) >= 1 : outside)) return { qty: whole, left: `0.${frac}` };
  return { qty: text, left: null };
}

export function nudge(text: string, by: number): string {
  const v = Number(text);
  if (!Number.isFinite(v) || v <= 0) return text;
  const next = Math.round((v + by) * 100) / 100;
  return next > 0 ? f2(next) : text;
}

const FLOAT = "↗ Float";
/** Height a Preview's answer and its Send need to be read. */
const ANSWER_H = 160;

/** How long a line that only tells stays over the chart. */
const SAID_MS = 8000;
/** The answers over the charts: what Esc does to each, and the last one opened or touched. */
const answers = new WeakMap<Element, { esc: () => void; at: number }>();
let touches = 0;
/** Something else that is open, or a tile being moved: Esc is for that first. */
const OPEN_ELSE = ".full-chart, .fold.more, .hint.open, .dt-grp-menu:not([hidden]), body.dt-moving";
if (typeof window !== "undefined")
  window.addEventListener(
    "keydown",
    (e) => {
      if (e.key !== "Escape" || escUsed() || document.querySelector(OPEN_ELSE)) return;
      const at = document.activeElement;
      if (at?.closest(".xe-panel") || (at?.matches("input, textarea, select") && !at.closest(".dt-order"))) return;
      const open = [...document.querySelectorAll(".dt-answer.is-open")].filter((x) => answers.has(x)).sort((a, b) => answers.get(b)!.at - answers.get(a)!.at);
      const mine = open.find((x) => x.parentElement?.contains(at)) ?? open[0];
      if (mine) answers.get(mine)!.esc();
    },
    true,
  );

export function daytradeTile(o: TileOpts): Tile {
  const chartSizes = o.chartSizes ?? TILE_SIZES;
  const k: TileKept = checkTileOf(chartSizes, o.kept);
  let gone = false;
  let held: TileHeld | null = null;
  let busy = false;
  // A Preview posted and not answered yet.
  let asking = false;
  let interrupted = false;
  let waitNote: HTMLElement | null = null;
  // The line of the last tap on Preview, until its answer or other words take its place.
  let checkLine: HTMLElement | null = null;
  // That tap's own count: any change since ended what it asked for.
  let checkGen = 0;
  // The tap on its way ended a Preview held before it.
  let replacing = false;
  // The line that says a Preview was ended by anything but a tap here.
  let endedLine: Element | null = null;
  let tick: ReturnType<typeof setInterval> | null = null;
  let quote: any = null;
  // When the quote shown stops being a price, by Schwab's own time of it; a quote read on its way, so no second one is asked over it.
  let quoteUntil = 0;
  let quoteAsking = false;
  /** Whose order the quote may price: one asked for an Alpaca stock can come from a source no other broker's order is priced from. */
  let quoteFor: "alpaca" | undefined;
  // The tap on its way priced from the quote, and the last such tap whose quote then failed.
  let pricedTap: number | null = null;
  let priceLost: number | null = null;
  let view: any = null;
  let viewErr: string | null = null;
  // When the view shown was heard here; the right to act is the read's own (freshOf).
  let heardAt: number | null = null;
  let unfollow: (() => void) | null = null;
  let chart: ChartView | null = null;
  let chartFor = "";
  let chartMaking = false;
  let tg: TicketGuardCtl | null = null;
  // Each order form made counts up: an older form's sizer is heard no more.
  let mounts = 0;
  // The stop and target of a BUY here, where the server keeps them.
  let xr: ExitRowCtl | null = null;
  // Stops for real money on, as last read; null until a read says.
  let liveExits: boolean | null = null;
  const letGoGuard = () => {
    tg?.banner.remove();
    tg?.retire();
    tg = null;
    xr?.stop();
    xr = null;
    liveExits = null;
    closeProtect();
    mounts++;
  };
  // An end not confirmed since the last Preview: said again with the next one.
  let unconfirmed = false;
  // The account the view could act in last, and the last one it named.
  let lastAct: string | null = null;
  let lastSeen: string | null = null;
  let lastMask = "";
  // Why Send waits for a whole read of the held Preview's account, or null.
  let paused: string | null = null;
  // The last account the sizer's Risk $ and offset were read for.
  let lastScope: string | null = null;
  let autoSkippedSub = "";
  let syncFillPxBtn = () => {};
  let toShares: (() => void) | null = null;
  let setType: ((t: OrderType) => void) | null = null;
  const who = (b: Bucket | null) => `Tile ${o.index + 1}${b ? ` · ${b.name}` : ""}`;
  // Every Preview this tile holds ends on any change; an end not confirmed is said above the page, and again with the next Preview here.
  // Seen off the page once, the tile is done: put back, it sends nothing.
  const own = new Owner({
    tile: true,
    alive: () => !gone && el.isConnected,
    // An account not named while Send waits for a whole read is not a reason to end what is held.
    permit: () => ((idNow() === null && paused === null) || view?.on === false ? NOT_NOW : null),
    wait: () => (actNow() === null ? `${paused ?? "Not read fresh now"}: ${WAIT_WHOLE}` : null),
    lost: (why) => {
      held = null;
      hide();
      if (gone || !el.isConnected) return;
      say(why, "warn");
      endedLine = out.firstElementChild;
    },
    // Said in the tile only while it still shows that Preview's account and symbol; above the page it is said always.
    unconfirmed: (p) => {
      const t = p as TileHeld;
      if (gone || !el.isConnected || t.bucket !== k.bucket || t.key !== k.account || t.account !== idNow() || t.symbol !== k.symbol) return;
      unconfirmed = true;
      if (!out.textContent?.includes(UNCONFIRMED)) out.append(note(UNCONFIRMED, "warn"));
    },
    serves: () => {
      const b = bucketOf(k.bucket);
      return b ? { broker: b.broker, live: b.live } : null;
    },
    // Its switch read as off or not read, by any tap or read: no read of it acts until one asked after now comes back whole, and the page reads it again.
    switchLost: () => {
      const b = bucketOf(k.bucket);
      if (!b) return;
      revokeReads(b.broker, b.live);
      o.notOn?.(b.id);
    },
  });
  const cells = new CancelCells(
    () => {
      const b = bucket();
      if (b) readNow(b, account());
    },
    (q, ans) => orderNotice(`Tile ${o.index + 1} · ${q}`, ans),
  );

  /** The unit a LIVE tile was on when its session took it away: kept as its own until shares are set, and back in regular hours. */
  let unitWas: SizeUnit | null = null;
  /** The type an Alpaca LIVE tile was on when its session took it away. */
  let typeWas: OrderType | null = null;
  /** The size in the box is a Close's own, not typed. */
  let closeSize = false;
  let hoursNote: HTMLElement | null = null;
  /** That type comes back, unless shares typed in place of dollars or a price set by hand since are for the limit. */
  const typeBack = () => (unitWas && !closeSize && (k.size || sizeIns.shares?.value.trim())) || buyPx.dataset.auto === "0" || sellPx.dataset.auto === "0" ? null : typeWas;
  const keptNow = (): TileKept => ({ ...k, unit: unitWas && !k.size ? unitWas : k.unit, type: typeBack() ?? k.type });
  const save = () => o.save(keptNow());
  const bucket = (): Bucket | null => (k.bucket && o.open().includes(k.bucket) ? bucketOf(k.bucket) : null);
  const account = () => k.account;
  /** The account the view was read for, when it is the one picked; Alpaca has one per mode. null: not resolved. Shown, not acted on. */
  const idNow = (): string | null => {
    const b = bucket();
    return b ? resolvedOf(b, view, k.account) : null;
  };
  /** The account as one to act in: switched on as read, its last read whole, on, newer than the one before and within 25 seconds of its broker read, and the one picked; else null. Preview, Send, Close, Cancel and the sizer need it. */
  const actNow = (): string | null => {
    const b = bucket();
    if (!b || o.unread?.().includes(b.id) || viewErr || !actable(b, view) || !freshOf(b, k.account)) return null;
    return idNow();
  };
  /** Where this tile keeps its Risk $ and offset: per window, tile, account and mode; Alpaca's account by the name the ticket keeps for it across starts. */
  const scopeOf = (id: string) => `${o.where ?? "main"}.tile${o.index}.${k.bucket}.${scopeName(id)}`;
  const scopeName = (id: string) => (bucket()?.broker === "alpaca" && typeof view?.account?.scope === "string" && view.account.scope ? `s${view.account.scope}` : id);
  const sizeId = (): string | null => {
    const id = idNow();
    return id === null ? null : `${k.bucket}|${id}`;
  };

  const el = h("section", { class: o.sheet ? "dt-tile" : "dt-tile dt-compact", "data-tile": String(o.index) });
  const symIn = h("input", { class: "dt-sym", autocomplete: "off", spellcheck: "false", "aria-label": `Tile ${o.index + 1} symbol`, placeholder: "Symbol" }) as HTMLInputElement;
  const pick = h("select", { class: "dt-pick", "aria-label": `Tile ${o.index + 1} pick a symbol` }, h("option", { value: "" }, "Pick")) as HTMLSelectElement;
  const quoteBox = h("div", { class: "dt-quote", "aria-live": "off" });
  const priceBox = h("div", { class: "qh-host dt-price", "aria-live": "off", onclick: (e: Event) => (e.target as Element).closest("button") || priceBox.classList.toggle("open"), onpointerleave: () => priceBox.classList.remove("open") });
  const sizes = h("div", { class: "seg dt-csize", role: "group", "aria-label": "Chart bars" });
  const srcSel = h(
    "select",
    {
      class: "dt-src",
      "aria-label": `Tile ${o.index + 1} chart source`,
      onchange: () => {
        const v = srcSel.value;
        if (CHART_SOURCES.includes(v as (typeof CHART_SOURCES)[number])) k.chartSource = v as (typeof CHART_SOURCES)[number];
        else delete k.chartSource;
        save();
        endChart();
        chart = null;
        chartFor = "";
        void drawChart();
      },
    },
    h("option", { value: "", selected: !k.chartSource }, "Auto"),
    ...CHART_SOURCES.map((s) => h("option", { value: s, selected: k.chartSource === s }, s.toUpperCase())),
  ) as HTMLSelectElement;
  const chartBox = h("div", { class: "dt-chart" });
  const acctSel = h("select", { class: "dt-acct", "aria-label": `Tile ${o.index + 1} account` }) as HTMLSelectElement;
  const subSel = h("select", { class: "dt-sub", "aria-label": `Tile ${o.index + 1} sub-account`, hidden: true }) as HTMLSelectElement;
  const orderBox = h("div", { class: "dt-order" });
  const out = h("div", { class: "dt-out", "aria-live": "polite" });
  const sendBtn = h("button", { type: "button", class: "dt-send primary", hidden: true }, "Send") as HTMLButtonElement;
  const sendSays = h("span", { class: "dt-says", hidden: true });
  const clearBtn = h("button", { type: "button", class: "dt-clear quiet", hidden: true }, "Clear") as HTMLButtonElement;
  const posBox = h("div", { class: "dt-pos" });
  const ordersBox = h("div", { class: "dt-orders" });

  // The order form keeps each ticket's own field names, so that ticket's wantOf builds the body.
  let form = h("form", {}) as HTMLFormElement;
  let hiddenSym = h("input", { type: "hidden", name: "symbol" }) as HTMLInputElement;
  let limitHidden = h("input", { type: "hidden", name: "limit_price" }) as HTMLInputElement;
  let acctHidden = h("input", { type: "hidden", name: "account_id" }) as HTMLInputElement;
  let sizeIns: Partial<Record<SizeUnit, HTMLInputElement>> = {};
  const dollarsAre = h("span", { class: "dt-dollars-are", hidden: true });
  let buyPx = h("input") as HTMLInputElement;
  let sellPx = h("input") as HTMLInputElement;
  let sessionSel: HTMLSelectElement | null = null;
  let sessionManual = false;
  let lastAppliedPhase: string | null = null;
  let applyAutoSession: ((phase: string | null | undefined) => void) | null = null;

  let latestAccts: Acct[] = [];
  let activeGroupId: string | null = null;
  const acctHero = h("div", { class: "dt-acct-hero", "aria-live": "off" });
  const dragGrip = h("span", { class: "dt-drag-grip", title: "Drag to move or group", "aria-hidden": "true" }, "⠿");
  const grpMenu = h("div", { class: "dt-grp-menu", role: "menu", hidden: true });
  const groupBadge = h(
    "button",
    {
      type: "button",
      class: "dt-tile-badge",
      hidden: true,
      title: "Change group",
      "aria-haspopup": "menu",
      "aria-expanded": "false",
    },
  ) as HTMLButtonElement;
  const grpAddBtn = h(
    "button",
    {
      type: "button",
      class: "dt-tile-grp-add",
      title: "Group this tile with a Level 2 dock",
      "aria-haspopup": "menu",
      "aria-expanded": "false",
    },
    "Group…",
  ) as HTMLButtonElement;
  const moveLeftBtn = h(
    "button",
    {
      type: "button",
      class: "dt-tile-act",
      title: "Move tile left",
      "aria-label": `Move tile ${o.index + 1} left`,
      onclick: () => {
        tileMore.close();
        o.onMoveOrder?.(-1);
      },
    },
    "◀ Move left",
  ) as HTMLButtonElement;
  const moveRightBtn = h(
    "button",
    {
      type: "button",
      class: "dt-tile-act",
      title: "Move tile right",
      "aria-label": `Move tile ${o.index + 1} right`,
      onclick: () => {
        tileMore.close();
        o.onMoveOrder?.(1);
      },
    },
    "Move right ▶",
  ) as HTMLButtonElement;
  const floatBtn = h(
    "button",
    {
      type: "button",
      class: "dt-tile-act dt-tile-float",
      title: "Undock tile (float freely)",
      "aria-label": `Undock tile ${o.index + 1}`,
      "aria-pressed": "false",
      onclick: () => {
        tileMore.close();
        o.onToggleFloat?.();
      },
    },
    FLOAT,
  ) as HTMLButtonElement;
  const bigBtn = h(
    "button",
    {
      type: "button",
      class: "dt-big-btn",
      title: "Make this chart fill the window and the order area smaller",
      "aria-label": `Tile ${o.index + 1} big chart`,
      "aria-pressed": "false",
      onclick: () => o.onToggleBig?.(),
    },
    "⤢ Big chart",
  ) as HTMLButtonElement;
  const chartBar = h("div", { class: "dt-chart-bar", "aria-hidden": "true", title: "Drag down for a taller chart, up for a shorter one (double-click to reset)" });
  const closeGrpMenu = () => {
    grpMenu.hidden = true;
    groupBadge.setAttribute("aria-expanded", "false");
    grpAddBtn.setAttribute("aria-expanded", "false");
  };
  const openGrpMenu = () => {
    if (!grpMenu.hidden) {
      closeGrpMenu();
      return;
    }
    const groups = o.getGroups?.() ?? [];
    clear(
      grpMenu,
      ...groups.map((g) =>
        h(
          "button",
          {
            type: "button",
            role: "menuitem",
            class: `dt-grp-opt${activeGroupId === g.id ? " is-active" : ""}`,
            onclick: () => {
              closeGrpMenu();
              o.onAssignGroup?.(g.id);
            },
          },
          h("span", { class: `dt-dock-dot c-${g.color}`, "aria-hidden": "true" }),
          activeGroupId === g.id ? `✓ ${g.name}` : g.name,
        ),
      ),
      h(
        "button",
        {
          type: "button",
          role: "menuitem",
          class: "dt-grp-opt",
          onclick: () => {
            closeGrpMenu();
            o.onCreateGroup?.();
          },
        },
        "+ New group",
      ),
      activeGroupId
        ? h(
            "button",
            {
              type: "button",
              role: "menuitem",
              class: "dt-grp-opt",
              onclick: () => {
                closeGrpMenu();
                o.onAssignGroup?.(null);
              },
            },
            "Ungroup",
          )
        : null,
    );
    grpMenu.hidden = false;
    groupBadge.setAttribute("aria-expanded", "true");
    grpAddBtn.setAttribute("aria-expanded", "true");
  };
  groupBadge.addEventListener("click", (e) => {
    e.stopPropagation();
    openGrpMenu();
  });
  grpAddBtn.addEventListener("click", (e) => {
    e.stopPropagation();
    tileMore.close();
    openGrpMenu();
    grpMenu.querySelector("button")?.focus();
  });
  const onDocPointer = (e: Event) => {
    if (grpMenu.hidden) return;
    if (!grpWrap.contains(e.target as Node)) closeGrpMenu();
  };
  const onDocKey = (e: KeyboardEvent) => {
    if (e.key === "Escape" && !grpMenu.hidden) closeGrpMenu();
  };
  document.addEventListener("pointerdown", onDocPointer);
  document.addEventListener("keydown", onDocKey);
  const grpWrap = h("span", { class: "dt-grp-wrap" }, groupBadge, grpMenu);
  const tileMore = fold([grpAddBtn, moveLeftBtn, moveRightBtn, floatBtn], `Tile ${o.index + 1}`, () => (floatBtn.getAttribute("aria-pressed") === "true" ? "floating" : null));
  const tileChrome = h("span", { class: "dt-tile-chrome" }, grpWrap, tileMore.el);
  const addBtn = addButton(k.symbol, "line", () => chart?.lastPrice()?.price ?? null);
  const recBtn = recordDot(k.symbol);
  const aboutStock = () => (addAbout(addBtn, k.symbol), recordAbout(recBtn, k.symbol), stockAt(el, k.symbol, () => chart?.lastPrice()?.price ?? null));
  aboutStock();
  const headEl = h("header", { class: "dt-head" }, dragGrip, h("span", { class: "dt-n" }, String(o.index + 1)), symIn, pick, addBtn, recBtn, tileChrome, quoteBox);
  el.addEventListener("pointerdown", () => o.onFocus?.());
  const sendRow = h("div", { class: "dt-sendrow" }, sendSays, clearBtn, sendBtn);
  const qsStopMode = h(
    "select",
    { "aria-label": `Tile ${o.index + 1} stop mode` },
    h("option", { value: "trail_pct", selected: true }, "Trail %"),
    h("option", { value: "trail_dollar" }, "Trail $"),
    h("option", { value: "pct" }, "SL -%"),
    h("option", { value: "price" }, "SL $"),
  ) as HTMLSelectElement;
  const qsStopVal = h("input", { type: "number", step: "0.01", value: "2", "aria-label": `Tile ${o.index + 1} stop value` }) as HTMLInputElement;
  const qsTpMode = h(
    "select",
    { "aria-label": `Tile ${o.index + 1} target mode` },
    h("option", { value: "none", selected: true }, "No TP"),
    h("option", { value: "pct" }, "TP +%"),
    h("option", { value: "price" }, "TP $"),
    h("option", { value: "r_multiple" }, "TP R"),
  ) as HTMLSelectElement;
  const qsTpVal = h("input", { type: "number", step: "0.1", value: "2", "aria-label": `Tile ${o.index + 1} target value` }) as HTMLInputElement;
  const qsArmBtn = h(
    "button",
    {
      type: "button",
      class: "mini",
      onclick: () => {
        const b = bucket();
        const hd = b && idNow() !== null ? heldOf(b, view, k.symbol) : null;
        const entry = hd?.avg ?? (Number(quote?.last) > 0 ? Number(quote.last) : 0);
        if (!k.symbol || !(entry > 0)) return say("Need a symbol & price before arming SL/TP/Trail.", "warn");
        if (!hd && byDollars() && !(buyShown && buyShown > 0)) return say("The dollars typed do not come to a share: nothing was armed.", "warn");
        const qNum = hd?.qty ?? ((byDollars() ? buyShown : Number(sizeIns.shares?.value)) || 1);
        upsertQuasiRule({
          id: `dt-${o.index}-${k.symbol}-${Date.now()}`,
          symbol: k.symbol,
          side: "LONG",
          qty: detectInstrumentKind(k.symbol) === "crypto" ? Math.max(0.0001, qNum) : qNum > 0 ? qNum : 1,
          entryPrice: entry,
          stopMode: qsStopMode.value as StopMode,
          stopValue: Math.max(0, Number(qsStopVal.value) || 0),
          targetMode: qsTpMode.value as TargetMode,
          targetValue: Math.max(0, Number(qsTpVal.value) || 0),
          sessions: { regular: true, pre: true, post: true, overnight: true },
          limitOffsetType: detectInstrumentKind(k.symbol) === "crypto" ? "pct" : "cents",
          limitOffsetValue: detectInstrumentKind(k.symbol) === "crypto" ? 1 : 5,
          triggerSource: "last",
          state: "armed",
          trailHigh: entry,
          createdAt: Date.now(),
          updatedAt: Date.now(),
        });
        paintMarks();
        say(`Armed SL/TP/Trail on ${k.symbol} — drag pill on chart to adjust.`, "good");
      },
    },
    "Arm",
  );
  const qsSays = h("span", {}, ` · ${BROWSER_ONLY}`);
  const qsDetails = h(
    "details",
    { class: "dt-qs-wrap" },
    h("summary", { class: "small dim" }, "SL / TP / Trail", qsSays),
    h("div", { class: "dt-qs-row" }, qsStopMode, qsStopVal, qsTpMode, qsTpVal, qsArmBtn),
  );
  // Under the buttons, so opening it moves none of them.
  const exitEdit = h("div", { class: "xe-host" });
  const protBtn = h("button", { type: "button", class: "mini dt-protect", "aria-expanded": "false", hidden: true, onclick: () => (prot ? closeProtect() : openProtect()) }, "Protect") as HTMLButtonElement;
  const protHost = h("div", { class: "xp-host" });
  const protSaid = h("div", { class: "dt-exit-said", "aria-live": "polite" });
  const stops = exitReads();
  const xl = exitList({
    rows: () => exitsAll().rows,
    symbol: () => k.symbol,
    fresh: () => viewErr === null,
    unread: () => exitsAll().unread,
    sellAt: (r) => {
      const at = exitAt();
      const id = at && acctOf(at);
      if (!r.account || !id || r.account === id) return "To sell now, use SELL here.";
      return sellElsewhere(r, !subSel.hidden && [...subSel.options].some((x) => x.value === r.account) ? rowAccount(r, view) : null);
    },
    who: (r) => rowAccount(r, view),
    reread: rereadHere,
  });
  const exitArea = h("div", { class: "dt-exits" }, protBtn, protHost, protSaid, xl.el);
  // Over the chart: a line's words and question push nothing.
  const lineSaid = h("div", { class: "dt-line-said" });
  let prot: ReturnType<typeof protectPanel> | null = null;
  /** The account Protect was opened for, at a broker whose login has several. */
  let protFor: string | null = null;
  let lines: { chart: ChartView; bucket: string; ctl: ReturnType<typeof attachExitLines> } | null = null;
  const chartWrap = h("div", { class: "dt-chartwrap" }, h("div", { class: "dt-bar" }, sizes, srcSel, bigBtn), priceBox, chartBox, lineSaid);
  const acctRow = h("div", { class: "dt-acctrow" }, acctSel, subSel);
  const answerX = h("button", { type: "button", class: "dt-answer-x quiet", title: "Close (Esc)", "aria-label": `Tile ${o.index + 1}: close the answer`, onclick: () => shutAnswer() }, "×");
  // The answer lies over the chart's lower part; the phone's has its place in the sheet.
  const answerBox = h("div", { class: "dt-answer" }, ...(o.sheet ? [out, sendRow] : [h("div", { class: "dt-answer-sheet" }, out, sendRow, answerX)]));
  const orderParts = [h("div", { class: "dt-acctline" }, acctRow, acctHero), orderBox, answerBox];
  const sideBtns = (["buy", "sell"] as Side[]).map((s) => h("button", { type: "button", class: `dt-side-pick is-${s}`, onclick: () => void showOrder(true, s) }, s === "buy" ? "Buy" : "Sell"));
  const sheetName = h("b", { class: "dt-sheet-name" });
  // The sheet covers the chart and its halt.
  const sheetHalt = o.sheet ? haltBadge(() => k.symbol, { short: true }) : null;
  const haltLines = haltNote({
    symbol: () => k.symbol,
    from: () => (Number(freshQuote()?.last) > 0 ? { at: Number(freshQuote().last), what: "the last price" } : null),
    buy: () => ({ entry: dollarsAt("buy"), shares: buyShares() }),
  });
  const sheet = o.sheet
    ? h(
        "div",
        { class: "dt-sheet", role: "dialog", "aria-label": "Order", hidden: true },
        h("div", { class: "dt-sheet-head" }, sheetName, h("span", { class: "dt-sheet-halt" }, sheetHalt!.el, haltLines.line), h("button", { type: "button", class: "dt-sheet-x", "aria-label": "Close the order form", onclick: () => void showOrder(false) }, "×")),
        h("div", { class: "seg dt-side-seg", role: "group", "aria-label": "Side" }, ...sideBtns),
        ...orderParts,
      )
    : null;
  if (sheet) el.append(headEl, chartWrap, posBox, cells.told, ordersBox, exitArea, sheet);
  else el.append(headEl, chartWrap, chartBar, ...orderParts, exitEdit, posBox, cells.told, ordersBox, exitArea, qsDetails);

  // The form's fields and buttons and the Send line a request stands on; made again with the form.
  let controls: Element[] = [];
  let sendSaysText: Text | null = null;
  let sendBtnText: Text | null = sendBtn.firstChild instanceof Text ? sendBtn.firstChild : null;
  // The tile, or any part a request stands on, taken off the page by anything but the tile, even if put back: done for good.
  own.watch(
    () => [el, orderBox, out, sendRow, sendBtn, sendBtnText, sendSays, sendSaysText, symIn, acctSel, subSel, ...controls, ...(tg ? [tg.box, ...tg.box.querySelectorAll("input")] : [])],
    () => {
      const shown = el.isConnected;
      dispose();
      if (shown) clear(out, note(TOUCHED, "bad"));
    },
  );
  // Any edit of the symbol, the pick, the account or anything in the order box ends what this tile holds; the tile must be shown when a request posts.
  own.edits(el, () => [orderBox, symIn, pick, acctSel, subSel]);
  /** Where a request may still be posted from: the tile, its whole visible form and its answer line all on the page. */
  const mounted = () =>
    !gone && el.isConnected && el.contains(orderBox) && onPage(orderBox) && orderBox.contains(form) && onPage(form) && el.contains(out) && el.contains(sendRow) && controls.every((c) => c.isConnected && el.contains(c));
  /** A held Preview's Send: its button and single-text-node line saying exactly what it sends, on the page. */
  const sendWhole = (p: TileHeld) =>
    mounted() &&
    sendRow.contains(sendBtn) &&
    sendRow.contains(sendSays) &&
    onPage(sendSays) &&
    !!sendSaysText &&
    sendSays.childNodes.length === 1 &&
    sendSays.firstChild === sendSaysText &&
    sendSaysText.nodeType === Node.TEXT_NODE &&
    sendSaysText.data === `Sends: ${p.words}` &&
    sendSays.getAttribute("aria-label") === null &&
    sendSays.getAttribute("aria-labelledby") === null &&
    actionButtonOk(sendBtn, sendBtnText, p.live ? "Send · LIVE" : "Send");

  function clearWait() {
    waitNote?.remove();
    waitNote = null;
  }

  /** On top of the answer; in a sheet why Send waits stays first: only the top is sure to be in sight. */
  function sayAbove(n: HTMLElement) {
    if (sheet && waitNote && out.contains(waitNote)) waitNote.after(n);
    else out.prepend(n);
  }

  function say(text: string, kind: "info" | "warn" | "bad" | "good" = "info") {
    clearWait();
    clear(out, note(text, kind));
  }

  function hide() {
    paused = null;
    clearWait();
    sendBtn.hidden = true;
    sendBtn.disabled = true;
    clearBtn.hidden = true;
    sendSays.hidden = true;
    own.selfMutate(() => {
      sendSaysText = null;
      sendSays.textContent = "";
    });
  }

  /** The held Preview's account read again but not whole, or not read: Send waits, the Preview stays held. */
  function waitToSend(why: string) {
    interrupted = true;
    sendBtn.disabled = true;
    if (!waitNote || !out.contains(waitNote)) {
      waitNote = note(why, "warn");
      // The sheet's answer area is short: only its top is sure to be in sight.
      if (sheet) {
        out.prepend(waitNote);
        out.scrollTop = 0;
      } else out.append(waitNote);
    } else if (waitNote.textContent !== why) {
      waitNote.textContent = why;
    }
  }

  function readWhole() {
    paused = null;
    clearWait();
    syncSend();
  }

  /** A Preview held, asked or a Send on its way: a read that fails or names no account keeps it. */
  const inPlay = () => held !== null || asking || own.sending.length > 0;

  /** Send for the Preview held, worked out again from what is on the page now: never left off once it may go. */
  function syncSend() {
    if (held && !busy && !sendBtn.hidden && stillMine(held) && own.waiting() === null) {
      clearWait();
      sendBtn.disabled = false;
    }
  }

  /** Any change ends every Preview held, and a pending tap: Send is only ever for what was previewed, here. */
  function stale(why = CHANGED, resize = true): Promise<boolean> {
    const had = held;
    held = null;
    hide();
    if (had && !gone) say(why, "warn");
    const t = own.drop();
    // Nothing is held now: the stop's row and the sizer's shares follow what shows again.
    xr?.refresh();
    if (resize) tg?.refresh();
    return t;
  }

  /** Its time ran out at the server: nothing to end there. */
  function expire(why: string) {
    held = null;
    hide();
    void own.drop();
    say(why, "warn");
    endedLine = out.firstElementChild;
    tg?.refresh();
  }

  clearBtn.addEventListener("click", () => {
    void stale("Cleared: nothing was sent.");
    shutAnswer();
  });

  /** The answer goes as high as under the head, or in a low tile over it, but never past the tile's edge: nothing scrolls to what is there. */
  function fitAnswer() {
    const foot = answerBox.offsetTop;
    answerBox.style.setProperty("--dt-answer-room", `${Math.max(foot - headEl.offsetTop - headEl.offsetHeight, Math.min(foot, ANSWER_H))}px`);
  }
  const answerFits = sheet || typeof ResizeObserver === "undefined" ? null : new ResizeObserver(fitAnswer);
  for (const part of [headEl, chartWrap]) answerFits?.observe(part);

  let goes: ReturnType<typeof setTimeout> | undefined;
  /** Open while it has words. One that only tells, or that a change ended a Preview, goes by itself; a warning stays until ×, Esc or the next tap. */
  function showAnswer() {
    clearTimeout(goes);
    const words = out.childElementCount > 0;
    answerBox.classList.toggle("is-open", words);
    if (words) fitAnswer();
    if (words && !busy && !inPlay() && ![...out.querySelectorAll(".warn, .bad")].some((n) => n.textContent !== CHANGED)) goes = setTimeout(shutAnswer, SAID_MS);
  }
  /** Never with a Preview held or a Send on its way: what it says is then always in sight. */
  function shutAnswer() {
    if (held || own.sending.length) return;
    said?.takeRecords();
    clearTimeout(goes);
    answerBox.classList.remove("is-open");
  }
  const said = sheet
    ? null
    : new MutationObserver((changes) => {
        if (!out.childElementCount || changes.some((c) => c.addedNodes.length)) {
          answers.get(answerBox)!.at = ++touches;
          showAnswer();
        }
      });
  said?.observe(out, { childList: true });
  if (!sheet) answers.set(answerBox, { esc: () => (held && !clearBtn.hidden ? clearBtn.click() : shutAnswer()), at: 0 });
  el.addEventListener("pointerdown", () => {
    const mine = answers.get(answerBox);
    if (mine) mine.at = ++touches;
  });

  function showOrder(open: boolean, side?: Side, why?: string): boolean {
    if (!sheet || gone) return false;
    if (!open && own.sending.length) {
      sheet.querySelector(".dt-answer")?.scrollIntoView?.({ block: "nearest" });
      return true;
    }
    // Shut, or turned to the other side, what was previewed is no longer what shows.
    // Said outside a shut sheet too, and only of a Preview: never of a Send that was answered.
    const ended = !open && inPlay() && !own.sending.length ? CLOSED : undefined;
    if ((busy || inPlay()) && !own.sending.length && (!open || (side && side !== sheet.dataset.side))) void stale(open ? CHANGED : CLOSED);
    if (open && side && !own.sending.length) {
      sheet.dataset.side = side;
      for (const [i, b] of sideBtns.entries()) b.setAttribute("aria-pressed", String((i === 0) === (side === "buy")));
    }
    if (sheet.hidden === open) {
      sheet.hidden = !open;
      o.onSheet?.(open, ended);
    }
    if (open && why && !busy && !inPlay()) say(why, "warn");
    return open;
  }
  // Any field typed or picked in the tile, the symbol box's keystrokes too, ends what it holds; the chart's own controls do not,
  // and the account pickers say their own words.
  for (const ev of ["input", "change"])
    el.addEventListener(
      ev,
      (e) => {
        const t = e.target as Node;
        if (chartBox.contains(t) || tileChrome.contains(t) || exitArea.contains(t) || t === acctSel || t === subSel || t === pick) return;
        void stale(CHANGED, false);
      },
      true,
    );

  // ---- symbol

  function setSymbol(s: string) {
    const sym = s.trim().toUpperCase();
    if (sym && !SYMBOL_RE.test(sym)) {
      void stale();
      symIn.value = k.symbol;
      return say(`${sym}: a stock or fund symbol is capital letters, digits, . or -.`, "bad");
    }
    symIn.value = sym;
    if (sym === k.symbol) return;
    void stale();
    k.symbol = sym;
    aboutStock();
    hiddenSym.value = sym;
    quote = null;
    quoteUntil = 0;
    // Nothing typed for the last symbol carries over: prices follow the new quote, the stop is typed again.
    buyPx.dataset.auto = sellPx.dataset.auto = "1";
    buyPx.value = sellPx.value = "";
    const stopIn = form.querySelector<HTMLInputElement>('input[name="stop_price"]');
    if (stopIn) stopIn.value = "";
    closeProtect();
    clear(protSaid);
    xr?.refresh();
    tg?.refresh();
    autoPrices();
    clear(out);
    save();
    paintQuote();
    paintHeld();
    void drawChart();
    void readQuote();
    o.onSymbolChange?.(sym);
  }

  symIn.addEventListener("change", () => setSymbol(symIn.value));
  symIn.addEventListener("keydown", (e) => {
    if (e.key === "Enter") {
      e.preventDefault();
      setSymbol(symIn.value);
    }
  });

  let picksAt = 0;
  async function fillPicks() {
    if (Date.now() - picksAt < 30_000) return;
    picksAt = Date.now();
    const [sc, wl] = await Promise.all([get("/api/scanner"), get("/api/watchlists")]);
    const groups: HTMLElement[] = [];
    const rows: any[] = errorOf(sc) ? [] : (sc.data?.rows ?? []);
    const scanned = [...new Set(rows.map((r) => String(r.symbol ?? "")).filter((s) => SYMBOL_RE.test(s)))].slice(0, 30);
    if (scanned.length) groups.push(h("optgroup", { label: "Scanner" }, ...scanned.map((s) => h("option", { value: s }, s))));
    for (const l of errorOf(wl) ? [] : ((wl.data?.lists ?? []) as any[])) {
      const syms = ((l.items ?? []) as any[]).filter((i) => i.kind !== "option" && i.kind !== "future").map((i) => String(i.symbol));
      if (syms.length) groups.push(h("optgroup", { label: String(l.name) }, ...syms.map((s) => h("option", { value: s }, s))));
    }
    clear(pick, h("option", { value: "" }, "Pick"), ...groups);
  }
  pick.addEventListener("focus", () => void fillPicks());
  pick.addEventListener("pointerdown", () => void fillPicks());
  pick.addEventListener("change", () => {
    const s = pick.value;
    pick.value = "";
    if (s) setSymbol(s);
  });

  // ---- quote

  /** The quote to price and size from: for the symbol shown, real-time by Schwab's word, and younger than QUOTE_FRESH_MS by Schwab's own time; else none. */
  const freshQuote = (): any => (quote && !quote.problem && Date.now() < quoteUntil ? quote : null);

  const pricesFor = () => (exitAt()?.broker === "alpaca" ? ("alpaca" as const) : undefined);
  /** One quote read at a time, the tile's own, each within QUOTE_WAIT_MS: every answer for the symbol shown is applied, a failure too. */
  async function readQuote() {
    const sym = k.symbol;
    if (!sym || gone || quoteAsking) return;
    quoteAsking = true;
    const by = pricesFor();
    let f = await readFresh(sym, QUOTE_WAIT_MS, by);
    if (f.problem !== undefined && !gone && sym === k.symbol && (bucket()?.broker === "webull" || sessionSel?.value === "overnight")) {
      const wb = await readWebullLiveQuote(sym, sessionSel?.value === "overnight", QUOTE_WAIT_MS);
      if (wb && wb.problem === undefined) f = wb;
      else if (wb && wb.old && (!f.old || (typeof wb.age === "number" && (typeof f.age !== "number" || wb.age < f.age)))) {
        f = wb;
      }
    }
    quoteAsking = false;
    if (gone) return;
    if (sym !== k.symbol || (by && !pricesFor())) return void readQuote();
    quoteFor = by;
    quote = f.problem !== undefined ? { problem: f.problem, old: f.old, age: f.age } : f.q;
    quoteUntil = f.problem !== undefined ? 0 : f.until;
    // A tap priced from the quote now gone is not previewed: its price or size came from a quote no longer good.
    if (f.problem !== undefined && pricedTap !== null) {
      priceLost = pricedTap;
      own.touch(PRICE_OLD);
    }
    quoteMoved();
  }

  /** A quote applied or gone stale: the auto prices follow it and, while nothing is held or on its way, the sized shares too. */
  function quoteMoved() {
    autoPrices();
    syncFillPxBtn();
    if (!held && !busy) tg?.refresh();
    paintQuote();
    paintHeld();
  }

  /** A quote not read again in time is dropped: no price and no size come from it. */
  function ageQuote() {
    if (quote && !quote.problem && !freshQuote()) {
      quote = { problem: "no quote younger than 6 seconds", old: quote };
      quoteMoved();
    }
  }

  function paintQuote() {
    if (sheet || o.onQuote) {
      const q = quote?.problem ? quote.old : quote;
      const fin = (v: unknown) => (v !== null && v !== undefined && Number.isFinite(Number(v)) ? Number(v) : null);
      const last = q ? fin(q.last) : null;
      sheetName.textContent = `${k.symbol}${last === null ? "" : ` ${fPx(last)}`}${quote?.problem && last !== null ? " (old)" : ""}`;
      sheetHalt?.update();
      o.onQuote?.(k.symbol && q ? { last, pct: fin(q.net_pct), old: !!quote.problem } : null);
    }
    paintPrice();
    if (!k.symbol) return clear(quoteBox, h("span", { class: "dim" }, "No symbol"));
    if (!quote) return clear(quoteBox, h("span", { class: "dim" }, "…"));
    // Too old to price from: still shown, dim, with its mark; nothing is priced or sized from it.
    const q = quote.problem ? quote.old : quote;
    const why = quote.problem ? `Nothing is priced or sized from this quote: ${quote.problem}.` : "";
    if (!q) {
      sayOnce("quote.none", `No quote for ${k.symbol}: ${quote.problem}`, { still: () => !gone && !!quote?.problem && !quote.old });
      return clear(quoteBox, h("span", { class: "qh-old", title: why }, "no quote"));
    }
    const src = String(q.src ?? "Schwab's quote");
    const bid = Number(q.bid);
    const ask = Number(q.ask);
    const both = bid > 0 && ask > 0;
    quoteBox.classList.toggle("is-old", !!why);
    clear(
      quoteBox,
      both ? num(`${f2(bid)} × ${f2(ask)}`, src, "dt-ba") : h("span", { class: "dim" }, "no bid or ask"),
      both ? num(`${f2(ask - bid)} (${(((ask - bid) / ((ask + bid) / 2)) * 100).toFixed(2)}%)`, src, "dt-spr") : null,
      // Its place is kept: a quote growing old moves nothing.
      h("span", { class: "qh-old", title: why }, why ? "old" : ""),
    );
  }

  /** The price row of a chart whose source brings none of its own: the tile's own quote. */
  function paintPrice() {
    if (sheet) return;
    const q = quote?.problem ? quote.old : quote;
    if (!k.symbol || !q || chartBox.querySelector(".cv > .qh-host:not([hidden])")) return clear(priceBox);
    clear(priceBox, quoteHeader(q, view?.phase ?? getServerPhase()));
    priceBox.classList.toggle("price-old", !!quote.problem);
    if (quote.problem) priceBox.querySelector(".qh-last")?.after(h("span", { class: "qh-old", title: quote.problem }, "old"));
  }

  /** Webull takes whole shares only: a size in dollars goes as the shares it comes to. Alpaca takes the dollars themselves. */
  const byDollars = () => k.unit === "dollars" && bucketOf(k.bucket)?.broker === "webull";
  const dollarsAt = (side: Side) => (k.type === "limit" ? Number((side === "buy" ? buyPx : sellPx).value) : (sidePrice(freshQuote(), side) ?? 0));
  const dollarShares = (side: Side) => sharesFor(sizeIns.dollars?.value ?? "", dollarsAt(side));
  /** The shares a BUY of the size typed comes to, for a note alone; none for a percentage, which the ticket works out. */
  const buyShares = () => (k.unit === "shares" ? Number(sizeIns.shares?.value) : byDollars() ? dollarShares("buy") : k.unit === "dollars" ? Number(sizeIns.dollars?.value) / dollarsAt("buy") : null);

  /** The shares a BUY of the dollars typed comes to, as last shown. */
  let buyShown: number | null = null;
  /** Beside a size in dollars, the shares each side would ask for. */
  function paintDollars() {
    haltLines.update();
    if (held || busy) return;
    const typed = byDollars() && !!sizeIns.dollars?.value.trim();
    const [buy, sell] = [dollarShares("buy"), dollarShares("sell")];
    buyShown = typed ? buy : null;
    const sh = (n: number | null) => (n === null ? "needs a price" : `${n} sh`);
    const words = !typed ? "" : buy === sell ? `= ${sh(buy)}` : `= ${buy ?? "no price"} buy, ${sell ?? "no price"} sell`;
    if (dollarsAre.textContent !== words) dollarsAre.textContent = words;
    dollarsAre.hidden = !words;
  }

  /** What was on its way is over: the count follows what was typed meanwhile. */
  function rest() {
    busy = false;
    paintDollars();
    if (answerBox.classList.contains("is-open")) showAnswer();
  }

  /** The limit prices follow the ask (BUY) and the bid (SELL) until nudged or typed; with no ask or bid they stay empty. */
  function autoPrices() {
    if (held || busy) return;
    const q = freshQuote();
    const ask = Number(q?.ask);
    const bid = Number(q?.bid);
    const set = (el: HTMLInputElement, v: number) => {
      if (el.dataset.auto !== "1") return;
      const next = Number.isFinite(v) && v > 0 ? fPx(v) : "";
      if (el.value === next) return;
      el.value = next;
      // The sizer's share count follows the new price, so the size shown is the size previewed.
      if (el === buyPx) tg?.reprice();
    };
    set(buyPx, ask);
    set(sellPx, bid);
    paintDollars();
  }

  // ---- chart

  /** The size drawn: a longer view can be in other candles than the size kept. Null while no chart has said it. */
  let sizeDrawn: string | null = null;
  function paintSizes() {
    const lit = sizeDrawn ?? k.chart;
    clear(
      sizes,
      ...chartSizes.map((s) =>
        h(
          "button",
          {
            type: "button",
            "aria-pressed": String(lit === s),
            onclick: () => {
              if (lit === s) return;
              k.chart = s;
              save();
              endChart();
              chart = null;
              sizeDrawn = null;
              chartFor = "";
              paintSizes();
              void drawChart();
            },
          },
          s,
        ),
      ),
    );
  }

  function endChart() {
    lines?.ctl.stop();
    lines = null;
    chart?.dispose();
  }

  async function drawChart() {
    if (gone || chartMaking) return;
    if (!k.symbol) {
      endChart();
      chart = null;
      chartFor = "";
      return clear(chartBox, h("p", { class: "dim" }, "Type or pick a symbol."));
    }
    if (!chart) {
      chartMaking = true;
      const [st, wb, mm, al] = await Promise.all([o.schwab(), o.webull?.(), o.moomoo?.(), o.alpaca?.()]);
      chartMaking = false;
      if (gone) return;
      const explicit = k.chartSource || null;
      const tileBroker = k.bucket ? bucketOf(k.bucket)?.broker : undefined;
      const preferred =
        explicit ??
        (tileBroker === "webull" && wb?.usable
          ? "webull"
          : tileBroker === "alpaca" && al?.usable
            ? "alpaca"
            : null);
      chart = chartView({
        schwab: st,
        webull: wb,
        moomoo: mm,
        alpaca: al,
        avoidIbkr: explicit !== "ibkr",
        defaultSource: preferred,
        tile: true,
        onState: () => {
          const now = chart?.state().size ?? null;
          if (now === sizeDrawn) return;
          sizeDrawn = now;
          paintSizes();
        },
        state: {
          range: RANGE_OF[k.chart],
          size: k.chart,
          inds: ["volume", "vwap", "sessions"],
          ext: true,
        },
      });
      chartFor = "";
      chart.setSuppressStaticQuasiLines?.(true);
      const dtDragPrices = new Map<string, number>();
      chart.onMarkDrag?.((key, px) => {
        if (gone) return;
        dtDragPrices.set(key, px);
        paintMarks(dtDragPrices);
      });
      chart.onMarkDragEdge?.((key, edge) => {
        if (gone) return;
        if (edge === "cut") {
          dtDragPrices.delete(key);
          paintMarks(dtDragPrices);
          return;
        }
        if (edge !== "end") return;
        const px = dtDragPrices.get(key);
        dtDragPrices.delete(key);
        if (px !== undefined && key.startsWith("qs-")) {
          applyQuasiMarkDrag(key, px, Number(quote?.last) > 0 ? Number(quote.last) : null);
        } else if (px !== undefined && key.startsWith("w-")) stageWorking(key, px);
        paintMarks(dtDragPrices);
      });
      chart.onMarkCancel?.((key) => {
        if (gone) return;
        if (key.startsWith("qs-")) {
          cancelQuasiMark(key);
          paintMarks();
          return;
        }
        const bNow = bucket();
        const acctNow = idNow();
        if (key.startsWith("w-") && bNow && acctNow !== null) {
          const hit = workingOf(bNow, view, k.symbol, acctNow).find((x) => `w-${x.id}` === key);
          if (hit?.cancel) {
            const btn = ordersBox.querySelector<HTMLButtonElement>("button.cx-btn");
            if (btn) btn.click();
          }
        }
      });
      clear(chartBox, chart.el);
    }
    if (chartFor !== k.symbol) {
      chartFor = k.symbol;
      void chart.show(k.symbol);
    }
    paintMarks();
  }

  /** A working order's line let go at a new price: only then is it in the ticket, as if typed there. */
  function stageWorking(key: string, px: number) {
    const b = bucket();
    const w = (b ? workingOf(b, view, k.symbol, idNow()) : []).find((x) => `w-${x.id}` === key);
    if (!w) return;
    if (k.type !== "limit") return say("This tile is set to Market: the price was not filled in, and the order stays as it is.", "warn");
    const into = w.side === "sell" ? sellPx : buyPx;
    into.value = fmtMarkPx(px);
    into.dataset.auto = "";
    // What was previewed at the old price ends, and the sizes follow.
    void stale();
    if (into === buyPx) tg?.reprice();
    paintDollars();
    say(`Staged limit ${fmtMarkPx(px)} — cancel old working order & tap BUY/SELL to preview.`, "warn");
  }

  function paintMarks(dragMap?: Map<string, number>) {
    if (!chart) return;
    const b = bucket();
    const marks: PriceMark[] = [];
    const acct = idNow();
    const hd = b && acct !== null ? heldOf(b, view, k.symbol) : null;
    if (hd?.avg) {
      const last = Number(quote?.last) > 0 ? Number(quote.last) : hd.price;
      const pl = last ? (last - hd.avg) * hd.qty : null;
      marks.push({
        key: "entry",
        price: hd.avg,
        badge: `P: ${fmtMarkQty(hd.qty)}`,
        extra: pl !== null ? { text: ` ${fmtSignedDollar(pl)} `, cls: pl > 0 ? "up" : pl < 0 ? "down" : "" } : undefined,
        words: `@${fmtMarkPx(hd.avg)}`,
        kind: "position",
        tone: "blue",
        drag: false,
        cancel: false,
        src: `${hd.src} · filled position (immovable)`,
      });
    }
    for (const w of b ? workingOf(b, view, k.symbol, acct) : []) {
      if (!w.price || w.pending) continue;
      const key = `w-${w.id}`;
      const isSell = /\bsell\b/i.test(w.words);
      const px = dragMap?.get(key) ?? w.price;
      marks.push({
        key,
        price: px,
        badge: `${isSell ? "S" : "B"}: 0/?`,
        words: w.acct === "other" ? `${w.words} · ${NOT_CHECKED}` : `LMT@${fmtMarkPx(px)}`,
        kind: "working",
        tone: isSell ? "sell" : "buy",
        drag: actNow() !== null,
        cancel: false,
        src: w.src,
      });
    }
    for (const qm of buildQuasiMarks(k.symbol, exitsHere().rows)) {
      const dragPx = dragMap?.get(qm.key);
      marks.push(dragPx !== undefined ? { ...qm, price: dragPx, words: qm.words.replace(/@[\d.]+/, `@${fmtMarkPx(dragPx)}`) } : qm);
    }
    const q = quote && !quote.problem ? quote : null;
    if (Number(q?.high) > 0) marks.push({ key: "day-h", price: Number(q.high), words: "Day H", kind: "level", src: String(q.src ?? "") });
    if (Number(q?.low) > 0) marks.push({ key: "day-l", price: Number(q.low), words: "Day L", kind: "level", src: String(q.src ?? "") });
    chart.setMarks(marks);
    paintLines();
  }

  // ---- stops and targets the server keeps

  /** Where the server keeps stops for a stock here, with the account read now where a login has several; null: a coin, or an account not open. */
  function exitAt(): ExitPlace | null {
    const b = bucket();
    if (!b || detectInstrumentKind(k.symbol) === "crypto") return null;
    const id = b.broker === "webull" ? idNow() : null;
    return { broker: b.broker, mode: b.live ? "live" : "paper", ...(id === null ? {} : { account: id, name: accountWords(b, id) }) };
  }
  /** The account shown, at a broker whose login has several: with none named now, as with the login lapsed, the one picked. */
  const acctOf = (at: ExitPlace) => (at.broker === "webull" ? (at.account ?? (k.account || lastSeen)) : null);
  /** The rows of the last read there, this account's own. */
  function exitsHere(): { rows: ExitRow[]; unread: boolean } {
    const at = exitAt();
    return at ? stops(view, at.broker, acctOf(at)) : { rows: [], unread: false };
  }
  /** Every account's: a stop in one this tile cannot show has no other place to be sold or taken off from. */
  function exitsAll(): { rows: ExitRow[]; unread: boolean } {
    const at = exitAt();
    return at ? stops(view, at.broker) : { rows: [], unread: false };
  }
  /** The shares held here. Webull lists an option under its stock's symbol: a row said to be anything but a stock is not shares. */
  function sharesHere(b: Bucket): Held | null {
    const all = b.broker === "webull" && Array.isArray(view?.positions) ? { ...view, positions: view.positions.filter((p: any) => p?.asset === undefined || p.asset === "stock") } : view;
    return heldOf(b, all, k.symbol);
  }
  /** The server does stops here: on paper always, with real money only while its switch is on. */
  function served(): boolean {
    const m = exitAt()?.mode;
    return m === "paper" || (m === "live" && liveExits === true);
  }
  function rereadHere() {
    const b = bucket();
    if (b && !gone) readNow(b, k.account);
  }

  /** The server's lines on this tile's chart, for the broker and mode it trades in now. */
  function paintLines() {
    const at = exitAt();
    const on = at && `${at.broker}-${at.mode}-${k.account}`;
    if (lines && (lines.chart !== chart || lines.bucket !== on)) {
      lines.ctl.stop();
      lines = null;
    }
    if (chart && at && on && !lines)
      lines = {
        chart,
        bucket: on,
        ctl: attachExitLines({
          chart,
          broker: at.broker,
          mode: at.mode,
          symbol: () => k.symbol,
          rows: () => exitsHere().rows,
          who: (r) => rowAccount(r, view),
          say: (nodes) => clear(lineSaid, nodes.length ? h("div", { class: "co-banner", role: "alert" }, ...nodes) : null),
          reread: rereadHere,
        }),
      };
    lines?.ctl.paint();
  }

  /** Shares held that no open row covers: what Protect is for. */
  function uncovered(): Held | null {
    const b = bucket();
    const at = exitAt();
    const here = exitsHere();
    // With the stops not read, "none" is not known: a second one is never offered over it.
    if (!b || !at || !served() || actNow() === null || here.unread) return null;
    const hd = sharesHere(b);
    if (!hd || !(hd.qty > 0)) return null;
    const row = openRow(here.rows, at.mode, k.symbol);
    return row === null || (row.status === "on" && Number(row.qty) < hd.qty) ? hd : null;
  }

  function openProtect() {
    const b = bucket();
    const at = exitAt();
    const hd = uncovered();
    if (!b || !at || !hd || prot) return;
    const row = openRow(exitsHere().rows, at.mode, k.symbol);
    clear(protSaid);
    protFor = at.account ?? null;
    const panel = (prot = protectPanel({
      symbol: k.symbol,
      places: [at],
      start: row ? planOf(row) : (xr?.plan() ?? null),
      price: () => sharesHere(b)?.avg ?? null,
      qty: () => sharesHere(b)?.qty ?? null,
      may: (to) => (actNow() === null || (to.account !== undefined && to.account !== actNow()) ? NOT_READ_NOW : null),
      started: (r) => {
        // A late answer for one shut since is said above the page.
        if (prot === panel) {
          closeProtect();
          clear(protSaid, note(`On: ${rowPrices(r)}.`, "good"));
        }
        rereadHere();
      },
      shut: closeProtect,
      reread: rereadHere,
    }));
    protHost.append(prot.el);
    protBtn.setAttribute("aria-expanded", "true");
    prot.focus();
  }
  function closeProtect() {
    if (!prot) return;
    prot.stop();
    prot.el.remove();
    prot = null;
    protFor = null;
    protBtn.setAttribute("aria-expanded", "false");
  }

  /** The row, the list and Protect as the last read has them. */
  function paintExits() {
    xr?.refresh();
    // Where the server does the job, the browser's own row gives way to it; nowhere else.
    qsDetails.hidden = served();
    qsSays.hidden = exitAt() !== null;
    const id = exitAt()?.account;
    // Another account's shares are not the ones it was opened for.
    if (!served() || (protFor !== null && id !== undefined && id !== protFor)) closeProtect();
    protBtn.hidden = !prot && uncovered() === null;
    xl.paint();
  }

  // ---- account

  /** A bucket is hidden on Setup by its broker, Alpaca's mode, or all Webull accounts in that mode. */
  function bucketHidden(b: (typeof BUCKETS)[number]): boolean {
    const sh = shownNow();
    if (b.broker === "alpaca") return hides(sh, "Alpaca", `alpaca:${b.live ? "live" : "paper"}`);
    if (sh.brokers.includes("Webull")) return true;
    const wbAccts = latestAccts.filter((a) => a.broker.toLowerCase() === "webull" && a.live === b.live);
    return wbAccts.length > 0 && wbAccts.every((a) => hides(sh, "Webull", a.key));
  }

  function paintAccounts() {
    // A tile left on an account hidden since lets go of it, once nothing of it is on its way.
    const on = bucketOf(k.bucket);
    if (on && bucketHidden(on) && !inPlay()) return pickBucket("");
    const open = o.open();
    clear(
      acctSel,
      h("option", { value: "", selected: !k.bucket }, "Account"),
      ...BUCKETS.filter((b) => open.includes(b.id) && (b.id === k.bucket || !bucketHidden(b))).map((b) => h("option", { value: b.id, selected: b.id === k.bucket, class: b.live ? "real" : "" }, b.name)),
    );
    const unread = !!k.bucket && !!o.unread?.().includes(k.bucket);
    if (k.bucket && !open.includes(k.bucket)) acctSel.append(h("option", { value: k.bucket, selected: true, disabled: true }, `${bucketOf(k.bucket)?.name ?? k.bucket} (${unread ? "not read" : "off"})`));
  }

  function keepSize(v: string, byClose = false) {
    closeSize = byClose;
    const id = sizeId();
    k.size = v;
    k.sizeAt = v && id !== null ? id : "";
    save();
  }

  function emptySizes() {
    for (const i of Object.values(sizeIns)) if (i) i.value = "";
    keepSize("");
  }

  acctSel.addEventListener("change", () => pickBucket(acctSel.value as BucketId | ""));
  function pickBucket(next: BucketId | "") {
    if (next === k.bucket) return;
    // The old account's sizer is let go first: it writes nothing into the new account.
    letGoGuard();
    clear(out);
    void stale("Account changed: preview again.", false);
    k.bucket = next;
    k.account = "";
    autoSkippedSub = "";
    emptySizes();
    const b = bucketOf(next);
    unitWas = typeWas = null;
    // Alpaca LIVE starts on dollars, whatever the account before it was on.
    if (b && (b.id === "alpaca-live" || !b.units.includes(k.unit))) k.unit = b.starts;
    if (b && !b.types.includes(k.type)) k.type = b.types[0];
    save();
    mountBucket();
  }

  subSel.addEventListener("change", () => {
    if (subSel.value === k.account) return;
    clear(out);
    void stale("Account changed: preview again.", false);
    k.account = subSel.value;
    autoSkippedSub = "";
    closeProtect();
    clear(protSaid);
    // The old account's view, Close and Cancels go at once; nothing acts, and the sizer writes nothing, until the new one is read.
    followView();
    emptySizes();
    acctHidden.value = "";
    save();
  });

  /** A tile on a sub-account hidden on Setup goes to one shown: a cash account first, as the server picks when none is asked. The one it is on, after. */
  function skipSub(b: (typeof BUCKETS)[number], subs: ReturnType<typeof subAccounts>): string {
    const sh = shownNow();
    const anyVisible = subs.list.some((a) => !hides(sh, "Webull", webullKey(b.live, a.key)));
    const curId = k.account || subs.chosen;
    let picked = curId;
    if (curId && anyVisible && !inPlay()) {
      const ck = webullKey(b.live, curId);
      if (hides(sh, "Webull", ck)) {
        const vis = subs.list.filter((a) => !hides(sh, "Webull", webullKey(b.live, a.key)));
        const type = (id: string) => String(((view?.accounts ?? []) as any[]).find((x) => String(x.account_id) === id)?.account_type ?? "").toUpperCase();
        const firstVis = vis.find((a) => type(a.key) === "CASH") ?? vis[0];
        if (firstVis) {
          picked = firstVis.key;
          if (k.account !== firstVis.key && autoSkippedSub !== `${b.id}:${firstVis.key}`) {
            autoSkippedSub = `${b.id}:${firstVis.key}`;
            k.account = firstVis.key;
            save();
            queueMicrotask(() => {
              if (!gone && k.bucket === b.id && k.account === firstVis.key) followView();
            });
          }
        }
      }
    }
    return picked;
  }

  /** A sub-account hidden on Setup is not offered. */
  function fillSubs(b: (typeof BUCKETS)[number], subs: ReturnType<typeof subAccounts>, picked: string) {
    const sh = shownNow();
    const anyVisible = subs.list.some((a) => !hides(sh, "Webull", webullKey(b.live, a.key)));
    clear(
      subSel,
      h("option", { value: "", disabled: true, selected: !picked }, "Pick"),
      ...subs.list
        .filter((a) => !anyVisible || a.key === picked || !hides(sh, "Webull", webullKey(b.live, a.key)))
        .map((a) => h("option", { value: a.key, selected: a.key === picked }, a.words)),
    );
  }

  function repaintSubs() {
    const b = bucket();
    if (!b) return;
    const subs = subAccounts(b, view);
    const picked = skipSub(b, subs);
    if (!subSel.hidden) fillSubs(b, subs, picked);
  }

  void loadShown();
  const offShown = onShown(() => {
    if (gone) return offShown();
    paintAccounts();
    repaintSubs();
  });
  const offAccounts = onAccounts((accounts) => {
    if (gone) return offAccounts();
    latestAccts = accounts;
    paintAccounts();
    paintBalance();
    repaintSubs();
  });

  function numOrNull(v: unknown): number | null {
    return typeof v === "number" && Number.isFinite(v) ? v : null;
  }

  function matchGlobalAcct(b: Bucket, acctId: string | null): Acct | null {
    const mode = b.live ? "live" : "paper";
    const sh = shownNow();
    const candidates = latestAccts.filter((a) => a.broker.toLowerCase() === b.broker && a.live === b.live && !hides(sh, a.broker, a.key));
    if (!candidates.length) return null;
    if (b.broker === "alpaca") return candidates[0];
    if (acctId) {
      return candidates.find((a) => a.key === `webull:${mode}:${acctId}` || a.key.endsWith(`:${acctId}`)) ?? null;
    }
    return candidates.length === 1 ? candidates[0] : null;
  }

  function paintBalance() {
    const b = bucketOf(k.bucket);
    if (!b) {
      acctHero.className = "dt-acct-hero is-empty";
      clear(acctHero, h("span", { class: "dt-acct-hero-empty" }, "Pick an account above to view live balance"));
      o.onBalance?.(null);
      return;
    }
    const openB = bucket();
    const acctId = idNow();
    const lastG = openB ? lastGoodOf(openB, k.account) : lastGoodOf(b, k.account);
    const vAcct = view?.account ?? null;
    const gAcct = lastG?.account ?? null;
    const glob = matchGlobalAcct(b, acctId ?? (k.account || null));
    const figVal = (key: string) => glob?.figures.find((f) => f.key === key)?.value ?? null;
    const bp = numOrNull(vAcct?.buying_power) ?? numOrNull(gAcct?.buying_power) ?? figVal("buying_power") ?? glob?.available ?? null;
    const cash = numOrNull(vAcct?.cash) ?? numOrNull(gAcct?.cash) ?? figVal("cash") ?? glob?.cash ?? null;
    const equity = figVal("equity") ?? figVal("portfolio_value") ?? null;
    const dayPnlObj = glob?.pnls.find((p) => p.key === "day") ?? null;
    const dayPnl = dayPnlObj && Number.isFinite(dayPnlObj.dollars) ? dayPnlObj.dollars : null;
    const usingFallback = vAcct === null && (gAcct !== null || glob !== null);
    const isOff = !openB || view?.on === false;
    const stale = Boolean(viewErr) || Boolean(view?.problem) || usingFallback || Boolean(glob?.stale) || (openB ? !freshOf(openB, k.account) && view !== null : true);
    const label = acctId !== null ? accountWords(b, acctId) : gAcct && typeof gAcct.masked === "string" ? gAcct.masked : glob?.label ?? b.name;
    const src = String(vAcct?.src ?? gAcct?.src ?? glob?.figures[0]?.src ?? b.name);
    const primaryLabel = equity !== null ? "ACCT VALUE" : bp !== null ? "BUYING POWER" : "CASH";
    const primaryVal = equity !== null ? equity : bp !== null ? bp : cash;
    const statusText = !openB ? (o.unread?.().includes(b.id) ? "NOT READ" : "OFF") : view?.on === false ? "OFF" : view === null && primaryVal === null ? "READING…" : stale ? "STALE" : b.live ? "LIVE" : "PAPER";
    const statusCls = isOff ? "is-off" : view === null && primaryVal === null ? "is-wait" : stale ? "is-stale" : b.live ? "is-live" : "is-paper";

    acctHero.className = `dt-acct-hero${b.live ? " is-live" : " is-paper"}${stale && !isOff ? " is-stale" : ""}`;
    const metaNodes: (HTMLElement | null)[] = [];
    if (bp !== null && primaryLabel !== "BUYING POWER") {
      metaNodes.push(h("span", { class: "dt-acct-hero-item", title: src }, h("span", { class: "dt-acct-hero-k" }, "BP "), h("strong", {}, money(bp))));
    }
    if (cash !== null && primaryLabel !== "CASH") {
      metaNodes.push(h("span", { class: "dt-acct-hero-item", title: src }, h("span", { class: "dt-acct-hero-k" }, "Cash "), h("strong", {}, money(cash))));
    }
    if (dayPnl !== null) {
      metaNodes.push(
        h(
          "span",
          { class: `dt-acct-hero-item dt-acct-hero-pnl ${dayPnl > 0 ? "up" : dayPnl < 0 ? "down" : ""}` },
          `Day ${dayPnl > 0 ? "+" : ""}${money(dayPnl)}`,
        ),
      );
    }
    clear(
      acctHero,
      h(
        "div",
        { class: "dt-acct-hero-top" },
        h("span", { class: `dt-bal-mode ${b.live ? "is-live" : "is-paper"}` }, b.live ? "LIVE" : "PAPER"),
        h("span", { class: "dt-acct-hero-name" }, label),
        b.live && !sheet ? h("span", { class: "dt-acct-hero-real" }, "REAL MONEY") : null,
        h("span", { class: `dt-acct-hero-state ${statusCls}` }, statusText),
      ),
      h(
        "div",
        { class: "dt-acct-hero-main" },
        h("span", { class: "dt-acct-hero-lbl" }, primaryLabel),
        h("span", { class: "dt-acct-hero-amount", title: src }, primaryVal !== null ? money(primaryVal) : "—"),
      ),
      metaNodes.length ? h("div", { class: "dt-acct-hero-sub" }, ...metaNodes) : null,
    );
    const snapKey = `${b.id}:${acctId ?? (k.account || "default")}`;
    o.onBalance?.({
      key: snapKey,
      account: glob?.key ?? null,
      broker: b.broker,
      live: b.live,
      label,
      buyingPower: bp,
      cash,
      equity,
      dayPnl,
      stale,
      src,
    });
  }

  function followView() {
    unfollow?.();
    unfollow = null;
    view = null;
    viewErr = null;
    heardAt = null;
    liveExits = null;
    lastAct = lastSeen = null;
    lastMask = "";
    // Nothing of the old account stays: its banner and its sub-account list go too.
    subSel.hidden = true;
    clear(subSel);
    tg?.setView(null);
    const b = bucket();
    if (quoteFor && !pricesFor()) {
      quote = null;
      quoteUntil = 0;
      quoteFor = undefined;
      void readQuote();
    }
    paintHeld();
    paintBalance();
    if (!b) return;
    unfollow = follow(b, k.account, (v, err, at) => {
      view = v;
      viewErr = err;
      heardAt = at;
      heard();
    });
  }

  function heard() {
    const b = bucket();
    if (!b) return;
    // Never swapped under a Preview: the row it was made from stays until that is over.
    if (view && !busy && !inPlay()) liveExits = view.exits_live_on === true;
    const subs = subAccounts(b, view);
    subSel.hidden = !subs.pick;
    const picked = skipSub(b, subs);
    if (subs.pick) fillSubs(b, subs, picked);
    const now = idNow();
    const act = actNow();
    const mask = b.broker === "alpaca" && now !== null ? maskedOf(view) : "";
    // Any change of the account shown ends what was on its way; another account also empties the size.
    const other = (now !== null && lastSeen !== null && now !== lastSeen) || (!!mask && !!lastMask && mask !== lastMask);
    // The held account read again but not whole, not read, or no account named: Send waits for a whole read; what is held, asked or on its way stays.
    const waits = !other && act === null && inPlay() && view?.on !== false && (now === null || held === null || held.account === now);
    if (waits) {
      paused = viewErr ? `Not read now (${viewErr})` : view?.problem ? `Not read whole now (${view.problem})` : "Not read fresh now";
      // Said only of a Preview held or still being checked: with a Send on its way, or a Preview already ended, none is held.
      if (held !== null || (checkLine?.isConnected && checkGen === own.now)) waitToSend(`${paused}: ${WAIT_WHOLE}`);
      else clearWait();
    } else if (paused !== null && !other && act !== null && (held === null || act === held.account)) readWhole();
    // An account off or not the one picked: what was held ends, and only a fresh read as on, then a new Preview, sends.
    else if (act !== lastAct || other || (paused !== null && held !== null)) {
      paused = null;
      if (b.broker !== "alpaca") acctHidden.value = act ?? "";
      void stale(act === null ? NOT_NOW : "Account changed: preview again.");
      if (other) {
        emptySizes();
        // The same shown name with a new key: the service was started again, or another account ends alike.
        say(mask === lastMask ? "The account's key changed (the service started again, or another account ends alike): the size is emptied. Preview again." : "The account shown changed: the size is emptied. Preview again.", "warn");
      }
    }
    // A size belongs to the account it was set in; one set before any account was read belongs to none.
    if (now !== null && k.size && k.sizeAt !== `${k.bucket}|${now}`) {
      const before = !k.sizeAt;
      emptySizes();
      say(before ? "The size was set before the account was read: it is emptied. Type it again." : "The size kept was set in another account: it is emptied.", "warn");
    }
    lastAct = act;
    if (now !== null) lastSeen = now;
    if (mask) lastMask = mask;
    // The sizer's Risk $, offset and stop are this tile's, in this account: another account reads its own, and a sized count goes.
    const scope = act === null ? null : scopeOf(act);
    if (tg && scope !== null && scope !== lastScope) {
      const resized = tg.rescope();
      if (lastScope !== null && resized) say("Sized again for this account: the shares shown are its own. Preview again.", "info");
      lastScope = scope;
    }
    tg?.setView(view);
    applyAutoSession?.(view?.phase ?? getServerPhase());
    paintHeld();
    paintBalance();
    syncSend();
  }

  // ---- order area, made again for each account

  function mountBucket() {
    own.selfMutate(mountForm);
  }

  function mountForm() {
    letGoGuard();
    controls = [];
    const mine = mounts;
    stale();
    lastScope = null;
    sessionSel = null;
    sessionManual = false;
    lastAppliedPhase = null;
    applyAutoSession = null;
    syncFillPxBtn = () => {};
    toShares = null;
    setType = null;
    const b = bucketOf(k.bucket);
    const open = bucket();
    el.classList.toggle("dt-live", !!b?.live);
    paintAccounts();
    followView();
    if (!b) return clear(orderBox, note("Pick the account this tile trades in.", "info"));
    if (!open && o.unread?.().includes(b.id)) return clear(orderBox, note(`${b.name}'s switch could not be read: it is read again ${sheet ? "every few seconds" : "each minute"}.`, "warn"));
    if (!open) return clear(orderBox, note(`${b.name} is off: switch it on in Setup.`, "warn"), h("a", { class: "button", href: "/setup?tab=brokers", "data-nav": "1" }, "Setup"));

    hiddenSym = h("input", { type: "hidden", name: "symbol", value: k.symbol }) as HTMLInputElement;
    limitHidden = h("input", { type: "hidden", name: "limit_price" }) as HTMLInputElement;
    acctHidden = h("input", { type: "hidden", name: "account_id" }) as HTMLInputElement;
    if (b.broker !== "alpaca") acctHidden.value = idNow() ?? "";
    const sideBuy = h("input", { type: "radio", name: "side", value: "buy", checked: true, hidden: true });
    const sideSell = h("input", { type: "radio", name: "side", value: "sell", hidden: true });
    const typeSel = h("select", { name: "order_type", hidden: true }, h("option", { value: "limit" }, "LIMIT"), h("option", { value: "market" }, "MARKET")) as HTMLSelectElement;
    sizeIns = {};
    for (const u of b.units) {
      const name = u === "shares" ? "qty" : u === "dollars" ? "notional" : "percent";
      sizeIns[u] = h("input", { name, inputmode: "decimal", autocomplete: "off", class: "dt-size", "aria-label": `Tile ${o.index + 1} ${UNIT_WORD[u]}` }) as HTMLInputElement;
    }
    const active = () => sizeIns[k.unit] ?? sizeIns[b.starts]!;
    active().value = k.size;
    const unitSeg = h("div", { class: "seg dt-units", role: "group", "aria-label": "Size in" });
    const typeSeg = h("div", { class: "seg dt-types", role: "group", "aria-label": "Order type" });
    buyPx = h("input", { inputmode: "decimal", autocomplete: "off", class: "dt-px", "aria-label": `Tile ${o.index + 1} BUY limit` }) as HTMLInputElement;
    sellPx = h("input", { inputmode: "decimal", autocomplete: "off", class: "dt-px", "aria-label": `Tile ${o.index + 1} SELL limit` }) as HTMLInputElement;
    buyPx.dataset.auto = sellPx.dataset.auto = "1";
    const nudger = (px: HTMLInputElement, by: number, word: string) =>
      h(
        "button",
        {
          type: "button",
          class: "dt-nudge",
          "aria-label": `${word} ${by > 0 ? "up" : "down"} a cent`,
          onclick: () => {
            px.dataset.auto = "0";
            px.value = nudge(px.value, by);
            syncTrackBtn();
            px.dispatchEvent(new Event("input", { bubbles: true }));
          },
        },
        by > 0 ? "+" : "−",
      );
    const pxRow = (px: HTMLInputElement, word: string) => h("div", { class: "dt-pxrow" }, nudger(px, -CENT, word), px, nudger(px, CENT, word));
    const buyRow = pxRow(buyPx, "BUY");
    const sellRow = pxRow(sellPx, "SELL");
    const trackBtn = h(
      "button",
      {
        type: "button",
        class: "mini dt-track-btn",
        "aria-pressed": "true",
        title: "Keep Limit price tracking the live quote automatically",
      },
      "Track: ON",
    ) as HTMLButtonElement;
    const syncTrackBtn = () => {
      const show = k.type === "limit";
      trackBtn.hidden = !show;
      const on = buyPx.dataset.auto === "1" || sellPx.dataset.auto === "1";
      trackBtn.setAttribute("aria-pressed", String(on));
      trackBtn.textContent = on ? "Track: ON" : "Track";
    };
    trackBtn.addEventListener("click", () => {
      const turnOn = buyPx.dataset.auto !== "1" && sellPx.dataset.auto !== "1";
      buyPx.dataset.auto = sellPx.dataset.auto = turnOn ? "1" : "0";
      syncTrackBtn();
      if (turnOn) {
        autoPrices();
        tg?.refresh();
      }
    });
    const fillPxBtn = h(
      "button",
      {
        type: "button",
        class: "mini dt-fill-px",
        hidden: true,
      },
      "Use mkt",
    ) as HTMLButtonElement;
    const fallbackPrices = () => {
      const q = quote?.problem ? quote.old : quote;
      const ask = Number(q?.ask);
      const bid = Number(q?.bid);
      const last = Number(q?.last);
      const buy = Number.isFinite(ask) && ask > 0 ? ask : Number.isFinite(last) && last > 0 ? last : 0;
      const sell = Number.isFinite(bid) && bid > 0 ? bid : Number.isFinite(last) && last > 0 ? last : 0;
      return { buy, sell };
    };
    syncFillPxBtn = () => {
      const { buy, sell } = fallbackPrices();
      const show = k.type === "limit" && freshQuote() === null && (buy > 0 || sell > 0);
      fillPxBtn.hidden = !show;
      if (!show) return;
      const at = buy > 0 && sell > 0 && fPx(buy) !== fPx(sell) ? `${fPx(buy)}/${fPx(sell)}` : fPx(buy || sell);
      clear(fillPxBtn, "Fill", h("span", { class: "dt-fill-at" }, ` ${at}`));
      fillPxBtn.title = `Fill the BUY and SELL limits from the price shown: ${at}`;
    };
    fillPxBtn.addEventListener("click", () => {
      const { buy, sell } = fallbackPrices();
      if (!(buy > 0) && !(sell > 0)) return;
      buyPx.dataset.auto = sellPx.dataset.auto = "0";
      if (buy > 0) buyPx.value = fPx(buy);
      if (sell > 0) sellPx.value = fPx(sell);
      syncTrackBtn();
      tg?.reprice();
      stale();
      paintDollars();
      syncFillPxBtn();
    });
    for (const px of [buyPx, sellPx])
      px.addEventListener("input", (e) => {
        if (e.isTrusted) {
          px.dataset.auto = "0";
          syncTrackBtn();
        }
        stale();
        paintDollars();
      });

    if (b.sessions)
      sessionSel = h(
        "select",
        { name: "session", class: "dt-session", "aria-label": "Session" },
        h("option", { value: "regular" }, "Regular"),
        h("option", { value: "extended" }, "Extended"),
        h("option", { value: "overnight" }, "Overnight"),
      ) as HTMLSelectElement;
    if (sessionSel) sessionSel.value = k.session || "regular";

    const outside = () => !!sessionSel && sessionSel.value !== "regular";
    const unitBlockedOutside = (u: SizeUnit) => outside() && u !== "shares" && b.broker !== "webull";
    const marketOnly = () => !b.types.includes("limit") || (k.unit === "dollars" && b.broker === "alpaca");
    /** A unit picked in place: the prices, the view and the rest of the form stay as they are. */
    function setUnit(u: SizeUnit) {
      if (u === k.unit) return;
      unitWas = null;
      k.unit = u;
      emptySizes();
      shape();
      stale();
      paintDollars();
    }
    if (b.units.includes("shares")) toShares = () => setUnit("shares");
    setType = (t) => {
      if (typeWas) {
        typeWas = null;
        save();
      }
      if (t === k.type) return;
      k.type = t;
      buyPx.dataset.auto = sellPx.dataset.auto = "1";
      save();
      shape();
      // The Preview ends first: then the prices and the sized shares follow the new type.
      stale();
      autoPrices();
      tg?.refresh();
    };
    function shape() {
      if (unitBlockedOutside(k.unit)) {
        // A size typed in another unit never comes back as shares.
        if (b!.live) unitWas = k.unit;
        k.unit = "shares";
        emptySizes();
        hoursNote?.remove();
        if (!busy && !inPlay()) sayAbove((hoursNote = note(WHOLE_ONLY, "info")));
      } else if (!outside()) {
        hoursNote?.remove();
        k.type = typeBack() ?? k.type;
        if (unitWas && !k.size && !sizeIns.shares?.value.trim()) k.unit = unitWas;
        unitWas = typeWas = null;
      }
      if (outside()) {
        if (b!.id === "alpaca-live" && k.type !== "limit") typeWas = k.type;
        k.type = "limit";
      }
      if (marketOnly()) k.type = "market";
      for (const u of b!.units) sizeIns[u]!.hidden = u !== k.unit;
      clear(
        unitSeg,
        ...b!.units.map((u) =>
          h(
            "button",
            {
              type: "button",
              "aria-pressed": String(u === k.unit),
              title: unitBlockedOutside(u) ? WHOLE_ONLY : UNIT_SAYS[u],
              disabled: unitBlockedOutside(u),
              onclick: () => setUnit(u),
            },
            UNIT_WORD[u],
          ),
        ),
      );
      clear(
        typeSeg,
        ...(["market", "limit"] as OrderType[])
          .filter((t) => b!.types.includes(t))
          .map((t) =>
            h(
              "button",
              {
                type: "button",
                "aria-pressed": String(t === k.type),
                disabled: (t === "limit" && marketOnly()) || (t === "market" && outside()),
                onclick: () => setType?.(t),
              },
              t === "market" ? "Market" : "Limit",
            ),
          ),
      );
      typeSel.value = k.type;
      form.dataset.unit = k.unit;
      buyRow.hidden = sellRow.hidden = k.type !== "limit";
      syncTrackBtn();
      syncFillPxBtn();
      paintDollars();
    }

    form = h(
      "form",
      { class: "dt-form", "data-mode": b.live ? "live" : "paper" },
      hiddenSym,
      limitHidden,
      acctHidden,
      sideBuy,
      sideSell,
      typeSel,
      h("div", { class: "dt-sizerow" }, unitSeg, ...b.units.map((u) => sizeIns[u]!), dollarsAre, typeSeg, trackBtn, sessionSel, sessionSel ? hint(SESSION_HELP, "session") : null, fillPxBtn),
    ) as HTMLFormElement;
    form.noValidate = true;
    form.addEventListener("submit", (e) => e.preventDefault());
    form.addEventListener("input", (e) => {
      if (e.target === active()) keepSize(active().value);
      stale();
      paintDollars();
    });
    sessionSel?.addEventListener("change", () => {
      sessionManual = true;
      k.session = sessionSel!.value;
      save();
      shape();
      autoPrices();
      stale();
    });

    const exitBox = h("div");
    xr = attachExitRow({
      box: exitBox,
      editBox: exitEdit,
      broker: b.broker,
      mode: b.live ? "live" : "paper",
      ...(b.broker === "webull" ? { account: idNow } : {}),
      buys: () => exitAt() !== null,
      symbol: () => k.symbol,
      price: () => (k.type === "limit" ? Number(buyPx.value) || null : sidePrice(freshQuote(), "buy")),
      qty: () => (k.unit === "shares" ? Number(sizeIns.shares?.value) || null : null),
      rows: () => exitsHere().rows,
      off: () => (!b.live || liveExits === true ? null : liveExits === null ? "Reading…" : EXITS_OFF_LINE),
      busy: () => busy || inPlay(),
      onChange: () => {
        if (mine === mounts) void stale();
      },
      onWords: (w) => {
        if (sheet) out.dataset.exit = w;
      },
    });
    const g: TicketGuardCtl = attachTicketGuards({
      broker: b.broker,
      live: b.live,
      form,
      sym: hiddenSym,
      qty: sizeIns.shares ?? (h("input") as HTMLInputElement),
      limit: buyPx,
      getSide: () => "BUY",
      getType: () => (k.type === "limit" ? "LIMIT" : "MARKET"),
      isDollars: () => k.unit !== "shares",
      getEntryFallback: () => sidePrice(freshQuote(), "buy"),
      follow: true,
      rowStop: () => xr?.stopPrice(),
      frozen: inPlay,
      // Shares are sized only in an account read now as on; the Risk $ and offset kept are this tile's, in that account.
      ready: () => mine === mounts && actNow() !== null,
      scope: () => {
        const id = actNow();
        return id === null ? null : scopeOf(id);
      },
      // A window with none of its own starts from the last set in any window, for this tile, account and mode.
      lastScope: () => {
        const id = actNow();
        return id === null ? null : `tile${o.index}.${k.bucket}.${scopeName(id)}`;
      },
      // A stop worked out after a tap ends what the tap asked for: its request was fixed with the old one.
      onStopChange: () => {
        if (mine !== mounts) return;
        if (held || busy) void stale();
      },
      // The sizer wrote the shares, or took them away: a sized count is never kept, and anything previewed before is ended.
      onAutoQty: () => {
        if (mine !== mounts) return;
        if (k.unit === "shares") keepSize("");
        void stale();
      },
    });
    tg = g;
    form.append(...(sheet ? [exitBox, g.box] : [h("div", { class: "dt-planrow" }, exitBox, g.box)]));

    const buyBtn = h("button", { type: "button", class: "dt-buy", "aria-label": `Tile ${o.index + 1} BUY`, title: "Preview BUY order (nothing sends until you click Send)" }, "Preview BUY") as HTMLButtonElement;
    const sellBtn = h("button", { type: "button", class: "dt-sell", "aria-label": `Tile ${o.index + 1} SELL`, title: "Preview SELL order (nothing sends until you click Send)" }, "Preview SELL") as HTMLButtonElement;
    buyBtn.addEventListener("click", () => void tap("buy"));
    sellBtn.addEventListener("click", () => void tap("sell"));

    shape();
    autoPrices();
    applyAutoSession = (phaseRaw) => {
      const p = String(phaseRaw ?? "").trim().toLowerCase();
      if (p !== "pre" && p !== "regular" && p !== "post" && p !== "night" && p !== "closed") return;
      if (p !== lastAppliedPhase) {
        lastAppliedPhase = p;
        sessionManual = false;
      }
      if (!sessionSel || gone || busy || inPlay()) return;
      if (sessionManual) return;
      const want = workingOrderSessionForPhase(p, { supportsExtended: true, supportsOvernight: true });
      if (sessionSel.value !== want || k.session !== want) {
        sessionSel.value = want;
        k.session = want;
        save();
        shape();
        autoPrices();
        tg?.refresh();
      }
    };
    clear(
      orderBox,
      // Elsewhere the tile's own account line says where its orders go.
      sheet ? tg.banner : null,
      form,
      h("div", { class: "dt-sides" }, h("div", { class: "dt-side" }, buyBtn, buyRow), h("div", { class: "dt-side" }, sellBtn, sellRow)),
      sheet ? h("div", { class: "hlines" }, haltLines.cost) : haltLines.row(),
      sheet ? exitEdit : null,
    );
    controls = [form, hiddenSym, limitHidden, acctHidden, sideBuy, sideSell, typeSel, ...b.units.map((u) => sizeIns[u]!), buyPx, sellPx, buyBtn, sellBtn, ...(sessionSel ? [sessionSel] : []), ...(xr ? [exitBox] : [])];
    tg.setView(view);
    // A read heard before the form was made: its account's Risk $ and offset are read now.
    heard();
  }

  // ---- Preview and Send, through the ticket of the account shown

  function setSide(side: Side) {
    for (const r of form.querySelectorAll<HTMLInputElement>('input[name="side"]')) r.checked = r.value === side;
  }

  /** pin: the account Close read its shares in. */
  async function tap(side: Side, pin?: string) {
    if (busy) return;
    // What is held ends; the auto prices follow the quote as it is now, then the shares are sized again: a change shows and this tap ends.
    const shown = sizeIns.shares?.value ?? "";
    const pxShown = `${buyPx.value}|${sellPx.value}`;
    const dollarsShown = dollarsAre.textContent;
    const planShown = JSON.stringify(xr?.plan() ?? null);
    const had = held !== null;
    void stale(CHANGED, false);
    if (bucket()?.id === "alpaca-live") {
      // An order for the hours before is never asked for: it would wait for the next open.
      const was = k.session;
      applyAutoSession?.(lastAppliedPhase);
      if (k.session !== was) return say(HOURS_MOVED, "warn");
    }
    const g0 = own.now;
    autoPrices();
    tg?.refresh();
    if ((sizeIns.shares?.value ?? "") !== shown) return say(RESIZED, "warn");
    const recounted = dollarsAre.textContent !== dollarsShown;
    if (`${buyPx.value}|${sellPx.value}` !== pxShown) return say(k.type === "market" && recounted ? RESIZED : (side === "buy" ? buyPx : sellPx).value ? REPRICED : PRICE_GONE, "warn");
    // Only the count that was on the screen at the tap is ever asked for.
    if (recounted) return say(RESIZED, "warn");
    if (own.now !== g0 || (side === "buy" && JSON.stringify(xr?.plan() ?? null) !== planShown)) return say(CHANGED, "warn");
    const b = bucket();
    if (!b) return say("Pick the account first.", "bad");
    if (!k.symbol) return say("Type or pick a symbol.", "bad");
    if (k.type === "limit" && !(Number((side === "buy" ? buyPx : sellPx).value) > 0)) return say("A limit price, like 12.34.", "bad");
    // The account is pinned here: the Preview asks for this one, read now as on, or for none.
    const acct = actNow();
    if (acct === null) return say(idNow() === null ? READING : NOT_NOW, "warn");
    if (pin !== undefined && pin !== acct) return say("Account changed: preview again.", "warn");
    // The sizer works out a BUY: a SELL by shares goes only with shares typed, or Close's.
    if (side === "sell" && k.unit === "shares" && tg?.qtyAuto()) return say(SELL_TYPED, "warn");
    if (!(sizeIns[k.unit]?.value.trim() ?? "")) return say("Type the size, or wait for a price to size it.", "warn");
    const shares = byDollars() ? dollarShares(side) : undefined;
    if (shares === null) return say(dollarsAt(side) > 0 ? "A dollar size, like 500 or 500.50." : "No fresh price to turn the dollars into shares: wait for one, or use Limit.", "warn");
    if (shares === 0) return say(`$${sizeIns.dollars!.value.trim()} is less than one share at ${fPx(dollarsAt(side))}.`, "warn");
    const noExit = side === "buy" ? (xr?.problem() ?? null) : null;
    if (noExit !== null) return say(noExit, "warn");
    // The request is made here, once: nothing after a wait reads the form again.
    hiddenSym.value = k.symbol;
    setSide(side);
    limitHidden.value = k.type === "limit" ? (side === "buy" ? buyPx : sellPx).value.trim() : "";
    if (b.broker === "webull") acctHidden.value = acct;
    const want: Record<string, unknown> = { ...(b.broker === "alpaca" ? alpacaWant(form) : webullWant(form)) };
    if (shares !== undefined) want.qty = String(shares);
    const plan: ExitPlan | null = side === "buy" ? (xr?.plan() ?? null) : null;
    if (plan) want.exit = plan;
    // One stop on the ticket: with one in the row, the server works out its price.
    if (side === "sell" || plan?.stop) delete want.stop_price;
    if (b.broker === "webull") want.account_id = acct;
    else want.account_key = acct;
    // A limit that followed the quote, or shares sized from its ask, are good only while that quote is.
    const follows = k.type === "limit" && (side === "buy" ? buyPx : sellPx).dataset.auto === "1";
    const sizedBuy = k.type === "market" && side === "buy" && (shares !== undefined || (k.unit === "shares" && !!tg?.qtyAuto()));
    const fromQuote = follows || sizedBuy || (k.type === "market" && shares !== undefined);
    // Send quote_price only for quote-sized Webull market BUYs so fast 1¢ ticks do not reject LIMIT Previews.
    if (b.broker === "webull" && sizedBuy) {
      const px = sidePrice(freshQuote(), "buy");
      if (px) want.quote_price = String(px);
    }
    const req: TileReq = freeze({
      priceUntil: fromQuote ? quoteUntil : undefined,
      gen: own.now,
      api: b.api,
      broker: b.broker,
      live: b.live,
      account: acct,
      where: accountWords(b, acct),
      who: who(b),
      body: freeze({ ...want }),
      bucket: b.id,
      key: k.account,
      symbol: k.symbol,
      without: side === "buy" ? (xr?.missing() ?? null) : null,
    });
    const carry = unconfirmed;
    unconfirmed = false;
    busy = true;
    replacing = had;
    pricedTap = fromQuote ? req.gen : null;
    const checking = (checkLine = note("Checking…"));
    checkGen = req.gen;
    clear(out, checking);
    if (carry) out.append(note(UNCONFIRMED, "warn"));
    try {
      const off = await o.gate();
      // The old Preview's hold is freed before the new one is asked for, waiting at most END_WAIT_MS.
      const freed = await Promise.race([own.ending.then(() => true), new Promise<boolean>((r) => setTimeout(() => r(false), END_WAIT_MS))]);
      if (!freed) unconfirmed = true;
      if (gone || !el.isConnected) return;
      if (off) return say(off, "bad");
      // A change while waiting ends this tap; what the change said stays.
      if (!own.ok(req.gen)) {
        if (checking.isConnected) say(CHANGED, "warn");
        return;
      }
      if (bucket()?.id !== req.bucket || actNow() !== req.account || k.account !== req.key) return say("Account changed: preview again.", "warn");
      await askPreview(b, req);
      // Its answer was said above the page, not here: the sheet never stays on Checking, or on a Preview still held.
      if (sheet && checking.isConnected) say(PREVIEW_OVER, "warn");
    } finally {
      rest();
      replacing = false;
      pricedTap = null;
      // Nothing is held: a line that says a Preview still is goes, whatever the account reads say.
      if (held === null) clearWait();
      // Said in the tile only while it still shows this tap's account and symbol; above the page it was said already.
      const same = bucket()?.id === req.bucket && k.account === req.key && k.symbol === req.symbol;
      if ((carry || unconfirmed) && same && !gone && !out.textContent?.includes(UNCONFIRMED)) sayAbove(note(UNCONFIRMED, "warn"));
      unconfirmed = false;
    }
  }

  function accountWords(b: Bucket, id: string, v: any = view): string {
    if (b.broker === "webull") return webullName(v, id) || "the ticket's own";
    const m = maskedOf(v);
    // Alpaca's account comes from the ticket's own settings: a name shown from an old read says so.
    return m ? (viewErr || v !== view ? `${m} (last read)` : m) : id || "the ticket's own";
  }

  /** The ticket's answer to this request only: a late one is ended, never shown on what the tile shows now. */
  async function askPreview(b: Bucket, req: TileReq) {
    // The one post of this Preview: the owner checks, at this moment, that the request is still its latest, free to act, its form whole and its price fresh.
    const posting = own.preview(req, mounted);
    if (!posting) {
      if (gone || !el.isConnected) return;
      return say(req.priceUntil !== undefined && (Date.now() >= req.priceUntil || priceLost === req.gen) ? PRICE_OLD : CHANGED, "warn");
    }
    asking = true;
    // Cleared as the answer is taken, never a step before it: a read heard between would end it.
    const r = await posting.catch((e: unknown) => {
      asking = false;
      throw e;
    });
    asking = false;
    const a = previewAnswer(r, req.broker, req.live, req.body);
    // No other account named: read now, or Send waiting for a whole or fresh read of it.
    const acctHere = () => sameAccount(req.account, idNow());
    const here = () => own.ok(req.gen) && bucket()?.id === req.bucket && acctHere() && k.account === req.key && k.symbol === req.symbol;
    const holding = (ref: string, words: string, secs: number): TileHeld => freeze({ ...req, ref, words, until: Date.now() + secs * 1000, holdSecs: secs });
    if (a.kind === "refused") {
      if (here()) say(a.why, "bad");
      else lateSaid(req, a.why);
      return;
    }
    if (a.kind === "unusable") {
      // A ref given with an answer that cannot be used is freed at once, not left for its 2 minutes.
      if (a.ref) void own.end(holding(a.ref, `a Preview not usable · ${askedWords(req)}`, 120));
      const why = otherMode(r, req.broker, req.live) ? `The Preview did not say it is ${req.live ? "LIVE" : "paper"}: no Send. Preview again.` : (a.why ?? PREVIEW_UNUSABLE);
      if (here()) say(why, "warn");
      else lateSaid(req, why);
      return;
    }
    const d = a.data;
    const hold = typeof d.hold_for_s === "number" ? d.hold_for_s : 120;
    // The ticket's account is the one asked for: Webull names it; Alpaca gives the key of the account it read. An Alpaca exit whose read failed is said as not checked, never named.
    if (a.account !== null && a.account !== req.account) {
      void own.end(holding(a.ref, a.words, hold));
      const why = "The Preview is not for the account shown: no Send. Preview again.";
      if (here()) say(why, "bad");
      else lateSaid(req, why);
      return;
    }
    const says = `${a.words} · ${a.checked ? `account ${req.where}` : "account not checked"}`;
    const p = holding(a.ref, says, hold);
    if (!here()) return lateHeld(own, p);
    held = p;
    own.keep(p);
    clearWait();
    // The cap's long line last: the short ones share one.
    const facts = factLines(d, req.without);
    const cap = facts.filter((p) => p.textContent?.startsWith("Cap "));
    clear(out, h("p", {}, num(a.words, d.src)), ...facts.filter((p) => !cap.includes(p)), ...feeLines(d), ...cap);
    showSend(b, says);
    // Read not whole while it was asked: Send shows, waiting, said.
    const waitsNow = own.waiting();
    if (waitsNow !== null) waitToSend(waitsNow);
  }

  /** Send never shows without the line that says what it sends. */
  function showSend(b: Bucket, says: string) {
    own.selfMutate(() => {
      sendSays.textContent = `Sends: ${says}`;
      sendSaysText = sendSays.firstChild instanceof Text ? sendSays.firstChild : null;
      sendBtn.textContent = b.live ? "Send · LIVE" : "Send";
      sendBtnText = sendBtn.firstChild instanceof Text ? sendBtn.firstChild : null;
    });
    sendSays.className = b.live ? "dt-says real" : "dt-says";
    sendSays.hidden = false;
    clearBtn.hidden = false;
    sendBtn.hidden = false;
    sendBtn.disabled = false;
    sendBtn.className = b.live ? "dt-send primary real" : "dt-send primary";
    paintCountdown();
  }

  function paintCountdown() {
    if (!held) return;
    if (held.until - Date.now() <= 0) {
      const mins = Math.max(1, Math.round(held.holdSecs / 60));
      expire(`The ${mins} ${mins === 1 ? "minute" : "minutes"} ran out: preview again.`);
    }
  }

  /** Still the tile's own and free to act: held, nothing changed since, the tile on the page, and its account read whole now. */
  function stillMine(p: TileHeld): boolean {
    return heldHere(p) && p.account === actNow();
  }

  /** Still held here, its account read whole or not. */
  function heldHere(p: TileHeld): boolean {
    const id = idNow();
    return held === p && own.ok(p.gen) && p.bucket === k.bucket && sameAccount(p.account, id) && p.key === k.account && p.symbol === k.symbol && mounted();
  }

  /** Not free to act now: kept while only a whole read is missing, else ended. True when kept. */
  function keepOrEnd(p: TileHeld): boolean {
    const w = own.waiting();
    if (heldHere(p) && w !== null) {
      waitToSend(w);
      return true;
    }
    void stale();
    return false;
  }

  /** A Send's answer: in the tile only while nothing changed there since it was sent and its line is on the page; else, and always when it is not clear, in a notice above the page that leaving keeps. */
  function answer(p: TileHeld, n: (here: boolean) => (HTMLElement | null)[], unsure = false) {
    const here = own.ok(p.gen) && mounted() && k.bucket === p.bucket && actNow() === p.account && k.account === p.key && k.symbol === p.symbol;
    if (here) clear(out, ...n(true));
    if (here && !unsure) return;
    orderNotice(`${p.who} · ${p.words}:`, ...n(false));
  }

  sendBtn.addEventListener("click", () => void sendHeld());

  async function sendHeld() {
    const p = held;
    const b = bucket();
    if (!p || !b || busy) return;
    if (b.id === p.bucket && !stillMine(p) && heldHere(p) && keepOrEnd(p)) return;
    if (!stillMine(p) || b.id !== p.bucket) return void stale("Account changed: preview again.");
    if (!b.live) return place(b, p, () => sendWhole(p));
    interrupted = false;
    const lapse0 = lapsesOf(b, p.key);
    const arming = own.arm(p, () => sendWhole(p));
    sendBtn.disabled = true;
    if (!arming) {
      if (held === p) keepOrEnd(p);
      return;
    }
    busy = true;
    const r = await arming;
    rest();
    if (!stillMine(p)) {
      if (held === p && keepOrEnd(p)) return;
      return lateArm(p);
    }
    const a = armAnswer(r, p.broker);
    if (a.kind !== "armed") {
      void stale();
      return say(a.kind === "refused" ? a.why : NOT_ARMED, "bad");
    }
    if ((interrupted || lapsesOf(b, p.key) !== lapse0) && held === p) {
      syncSend();
      return;
    }
    if (!sendWhole(p)) {
      void stale();
      return;
    }
    busy = true;
    const m = await getWithin(b.switchPath, READ_MS);
    rest();
    const on = switchAnswer(m);
    switchRead(b.broker, b.live, on);
    if (!stillMine(p)) {
      if (held === p && keepOrEnd(p)) return;
      // Send was tapped, and the words in a sheet now shut or gone are out of sight.
      if (sheet && (gone || !onPage(out))) lateSaid(p, CLOSED_CHECKING);
      return;
    }
    if (on !== true) {
      void stale();
      return say(`${b.name} trading could not be read as on: nothing was sent. Preview again.`, "bad");
    }
    if ((interrupted || lapsesOf(b, p.key) !== lapse0) && held === p) {
      syncSend();
      return;
    }
    await place(b, p, () => sendWhole(p));
  }

  async function place(b: Bucket, p: TileHeld, whole: () => boolean) {
    // Checked once more right before the post: a tile left, changed or taken off the page sends nothing.
    if (!stillMine(p)) return;
    // The one post of this Send: the owner checks, at this moment, that it is still held, free to act, and its Send line and button on the page.
    const sending = own.send(p, whole);
    if (!sending) {
      if (held === p) keepOrEnd(p);
      return;
    }
    held = null;
    hide();
    busy = true;
    const r = await sending;
    rest();
    own.settled(p);
    const s = sendAnswer(r, p.broker, p.live);
    if (s.kind === "sent") {
      answer(p, () => [note(s.words, "good")]);
      if (p.body.side === "buy" && k.symbol === p.symbol && k.bucket === p.bucket) xr?.sent();
    } else if (s.kind === "held") {
      // The ticket still holds it: Send again stays, here only while nothing changed since.
      if (own.back(p)) {
        held = p;
        if (stillMine(p) || heldHere(p)) {
          clearWait();
          clear(out, note(s.words, "warn"));
          showSend(b, p.words);
          if (!stillMine(p)) keepOrEnd(p);
        } else void stale();
      }
      // Not kept here: it never says to send again.
      if (held !== p) answer(p, () => [note(HELD_ENDED, "warn")]);
    } else if (s.kind === "unclear") {
      // Ends the ref where the ticket never took it; a taken one is left as it is. Nothing is sent again.
      void own.end(p);
      answer(p, () => [note(mayBeOutAt(b), "warn"), s.detail ? h("p", { class: "small" }, `The ticket said: ${s.detail}`) : null], true);
    } else {
      const ok = await own.end(p);
      answer(p, () => [note(s.words, "bad"), ok ? note("This Preview is ended here: preview again.", "info") : note(UNCONFIRMED, "warn")]);
    }
    readNow(b, p.key);
  }

  // ---- position and working orders

  function close(b: Bucket, hd: Held, acct: string, fraction: 0.5 | 1 = 1) {
    // Its Preview and Send are in the sheet.
    showOrder(true, "sell");
    // Whatever was on its way or held ends before any field changes.
    if (busy) {
      void stale();
      return say("Wait: something was on its way. A Preview on its way is dropped; tap Close again.", "warn");
    }
    void stale();
    if (bucket()?.id !== b.id || actNow() !== acct) return say("Account changed: preview again.", "warn");
    if (view?.positions_fresh !== true) return say("The positions are not fresh: Close waits for the next read.", "warn");
    const coin = detectInstrumentKind(k.symbol) === "crypto";
    const c = closeQty(b, hd.freeText, !coin && !!sessionSel && sessionSel.value !== "regular");
    if (!(Number(c.qty) > 0) && c.left) return say(PART_WAITS(c.left), "warn");
    if (!(Number(c.qty) > 0)) return say("Nothing free to sell: the shares are held by a working sale.", "warn");
    const targetQty = fraction === 1 ? c.qty : String(computeQuickSellQty(Number(c.qty), 0.5, coin));
    if (!(Number(targetQty) > 0)) return say("Nothing free to sell.", "warn");
    if (!sizeIns.shares) return;
    // The unit changes in place: a typed SELL limit and the view stay.
    if (k.unit !== "shares") toShares?.();
    const toMarket = !coin && b.broker === "alpaca" && k.type === "limit" && !Number.isInteger(Number(targetQty));
    if (toMarket) setType?.("market");
    for (const i of Object.values(sizeIns)) if (i) i.value = "";
    sizeIns.shares.value = targetQty;
    // As if typed: the sizer leaves a Close's shares as they are.
    sizeIns.shares.dispatchEvent(new Event("input", { bubbles: true }));
    keepSize(targetQty, true);
    const sym = k.symbol;
    void tap("sell", acct).then(() => {
      // Said only on the Close it belongs to: its Preview held, with nothing changed since.
      const mine = held !== null && held.gen === own.now && held.symbol === sym && held.bucket === b.id && held.account === acct && (held.body as any).side === "sell";
      if (fraction === 1 && c.left && !gone && mine) sayAbove(note(b.broker === "webull" ? `Webull takes a fraction only up to 1 share: ${c.left} is left for an order of its own.` : PART_STAYS(c.left), "warn"));
      if (toMarket && !gone && mine) sayAbove(note(PART_MARKET, "warn"));
    });
  }

  const pageLink = (b: Bucket) => h("a", { href: b.page, "data-nav": "1" }, b.live ? `${b.name} ticket (F3: pick LIVE there)` : `${b.name} ticket (F3)`);
  const clock = (ms: number) => new Date(ms).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit", second: "2-digit" });

  /** The last read's sending, unclear and working orders, said as such and with no action, while the account cannot be read now; with none, where they are listed. */
  function lastRead(why: string): HTMLElement[] {
    const lb = bucketOf(k.bucket);
    if (!lb || !k.symbol || !why) return [];
    const g = lastGoodOf(lb, k.account);
    const acct = g ? resolvedOf(lb, g, k.account) : null;
    const ws = acct !== null ? workingOf(lb, g, k.symbol, acct) : [];
    if (!ws.length) return [h("p", { class: `small dt-f3${g ? "" : " warn"}` }, g ? "No pending order in the last read. Orders: " : "Not read here yet. Orders: ", pageLink(lb))];
    const at = lastGoodAt(lb, k.account);
    return [
      note(`${why} As last read, account ${accountWords(lb, acct!, g)}${at !== null ? ` (${at.read ? "read" : "heard"} at ${clock(at.at)})` : ""}; no Cancel here until it is read again:`, "warn"),
      ...ws.map((w) => orderLine(lb, w, acct!, true)),
      h("p", { class: "small dt-f3" }, "Orders: ", pageLink(lb)),
    ];
  }

  /** A read that is not the newest, with nothing held or working in the symbol: a mark says it, and the reason is said once. */
  function oldRead(b: Bucket, why: string): HTMLElement {
    sayOnce("daytrade.not-read", `${b.name}: ${why}`, { still: () => !gone && k.bucket === b.id && actNow() === null });
    return h("span", { class: "qh-old", title: why }, "old");
  }

  function paintHeld() {
    const b = bucket();
    paintMarks();
    paintBalance();
    paintExits();
    if (!k.symbol) {
      clear(posBox);
      return clear(ordersBox);
    }
    if (!b) {
      clear(posBox);
      const unsure = !!k.bucket && !!o.unread?.().includes(k.bucket);
      return clear(ordersBox, ...lastRead(!k.bucket ? "" : unsure ? "Its switch could not be read." : "This account is off."));
    }
    const acct = idNow();
    if (!view || acct === null) {
      // Nothing of another account, or of no read, shows here: no Close, no Cancel.
      const why =
        viewErr && !view
          ? `${b.name} could not be read: ${viewErr}`
          : view?.on === false
            ? `${b.name} is off: switch it on in Setup.`
            : view?.problem
              ? `${b.name}: ${view.problem}`
              : view
                ? "This is not the account picked: pick it again."
                : "";
      const g = viewErr && !view ? lastGoodOf(b, k.account) : null;
      const was = g ? resolvedOf(b, g, k.account) : null;
      if (was !== null && !heldOf(b, g, k.symbol) && !workingOf(b, g, k.symbol, was).length) clear(posBox, h("span", { class: "dim" }, "No position"), oldRead(b, why));
      else clear(posBox, why ? note(why, "warn") : h("span", { class: "dim" }, "Reading…"));
      return clear(ordersBox, ...lastRead(why ? "Not read now." : "Being read."));
    }
    const off = view.on === false;
    const hd = heldOf(b, view, k.symbol);
    const ws = workingOf(b, view, k.symbol, acct);
    const at = viewErr ? readAtOf(view) : null;
    const when = at !== null ? `, read at ${clock(at)}` : heardAt !== null ? `, heard at ${clock(heardAt)}` : "";
    const fresh = view.positions_fresh === true;
    const late = viewErr
      ? `Not read now (${viewErr}): this is the last read${when}, with no Close or Cancel until it is read again.`
      : fresh && !off && actNow() === null
        ? "Not read in time: no Close, Cancel or Send until it is read again."
        : "";
    const old = late && !hd && !ws.length ? oldRead(b, late) : fresh ? null : h("span", { class: "qh-old", title: "The positions are not fresh: the next read is within 10 seconds." }, "old");
    if (!hd) clear(posBox, h("span", { class: "dim" }, "No position"), old);
    else {
      const last = Number(quote?.last) > 0 ? Number(quote.last) : hd.price;
      const pl = hd.avg && last ? (last - hd.avg) * hd.qty : null;
      const pct = hd.avg && last ? (last / hd.avg - 1) * 100 : null;
      const src = `${hd.src}; price: ${last === hd.price ? "the broker's last read" : String(quote?.src ?? "Schwab's quote")}`;
      clear(
        posBox,
        num(`${qtyText(hd.qty)} @ ${hd.avg ? f2(hd.avg) : "—"}`, hd.src, "dt-held"),
        pl !== null && pct !== null ? num(`${signed(pl)} (${signed(pct)}%)`, src, pl >= 0 ? "up" : "down") : null,
        old,
        // Close only on a fresh read of a ticket that is on; else its page (F3).
        actNow() === null
          ? h("span", { class: "small dt-f3" }, "Close on ", pageLink(b))
          : h(
              "span",
              { class: "dt-close-grp", style: `display:inline-flex;gap:${sheet ? 10 : 3}px;align-items:center` },
              h("button", { type: "button", class: "mini dt-sell-half oe-sell-half", title: "Sell 50% (Preview)", onclick: () => close(b, hd, acct, 0.5) }, "50%"),
              h("button", { type: "button", class: "mini dt-sell-all oe-sell-all", title: "Sell 100% (Preview)", onclick: () => close(b, hd, acct, 1) }, "100%"),
              h("button", { type: "button", class: "dt-close", onclick: () => close(b, hd, acct, 1) }, "Close"),
            ),
      );
    }
    const said: HTMLElement[] = [];
    if (late && (hd || ws.length)) said.push(note(late, "warn"));
    if (off) said.push(note(`${b.name} is off: no Cancel here; its ticket page (F3) lists its orders.`, "warn"));
    if (view.problem) said.push(note(`${b.name}: ${view.problem}`, "warn"));
    posBox.append(...said);
    const noCancel = actNow() === null;
    clear(ordersBox, ...ws.map((w) => orderLine(b, w, acct, noCancel)), noCancel && ws.length ? h("p", { class: "small dt-f3" }, "Orders: ", pageLink(b)) : null);
    cells.done();
  }

  function orderLine(b: Bucket, w: Working, acct: string, old = false): HTMLElement {
    // An Alpaca row names the account only when its kept key is the one read now; else it is never given the account read now.
    const words = orderText(w.src, w.words, { warn: `${w.pending ? ` · ${w.pending}: it may be at the broker` : ""}${w.acct === "other" ? ` · ${NOT_CHECKED}` : ""}` });
    if (old || !w.cancel) return h("p", { class: "dt-ord dt-pending" }, words);
    const where = w.acct === "this" ? ` · account ${accountWords(b, acct)}` : w.acct === "other" ? ` · ${NOT_CHECKED}` : "";
    const bAt = b.id;
    const symAt = k.symbol;
    const cell = cells.cell({
      key: `${b.id}-${acct}-${w.id}`,
      question: `Cancel ${w.words}${where}${b.live ? " · LIVE" : ""}?`,
      yes: "Yes, cancel",
      live: b.live,
      named: w.words,
      // Posted only if, at that moment, signed in, the tile on the page in the same account read now, and the order still offered a Cancel by the last whole read.
      send: async () => {
        const r = cancelPost(b.api + "/cancel", { id: Number(w.id) }, () => !gone && onPage(el) && k.bucket === bAt && k.symbol === symAt && actNow() === acct && cancelOffered(b, k.account, w.id));
        if (!r) return note("Account changed or not read now: nothing was cancelled.", "warn");
        return cancelAnswer(await r);
      },
    });
    return h("p", { class: "dt-ord" }, cell, " ", words);
  }

  // ---- start

  symIn.value = k.symbol;
  hiddenSym.value = k.symbol;
  paintSizes();
  paintQuote();
  mountBucket();
  void drawChart();
  void readQuote();
  // Taken off the page by any means, the tile is done: what it holds ends at once.
  tick = setInterval(() => {
    if (!el.isConnected) return dispose();
    paintCountdown();
    // A view that stopped being fresh takes away the right to act, as a failed read does.
    if (actNow() !== lastAct) heard();
    own.check();
    syncSend();
    ageQuote();
    void readQuote();
  }, QUOTE_MS);

  const onClock = (e: Event) => {
    if (!gone) applyAutoSession?.((e as CustomEvent).detail?.phase);
  };
  const onQuasiTile = () => {
    if (!gone) paintMarks();
  };
  // The session ended: an answer awaited is said above the page only, so the tile's own line says so. A Send may have gone.
  const onSignedOut = () => {
    if (own.sending.length) say(SIGNED_OUT_SEND, "warn");
    else if (busy && checkLine?.isConnected) say(SIGNED_OUT_PREVIEW, "warn");
  };
  if (typeof window !== "undefined") {
    window.addEventListener("station:clock", onClock);
    window.addEventListener(QUASI_EVENT, onQuasiTile);
    for (const ev of [SIGNED_OUT, "station:logged-out"]) window.addEventListener(ev, onSignedOut);
  }

  function dispose(why?: string) {
    if (gone) return;
    gone = true;
    sheetHalt?.dispose();
    haltLines.dispose();
    answerFits?.disconnect();
    offShown();
    offAccounts();
    if (typeof window !== "undefined") {
      window.removeEventListener("station:clock", onClock);
      window.removeEventListener(QUASI_EVENT, onQuasiTile);
      for (const ev of [SIGNED_OUT, "station:logged-out"]) window.removeEventListener(ev, onSignedOut);
    }
    document.removeEventListener("pointerdown", onDocPointer);
    document.removeEventListener("keydown", onDocKey);
    if (tick) clearInterval(tick);
    // The sheet's own words go with it. With Send tapped, what its check comes to is said by itself.
    if (sheet && held && !busy) lateSaid(held, why ? LEFT : CLOSED);
    held = null;
    hide();
    // Every Preview held ends now; one whose end is not confirmed is said above the page.
    void own.kill(why);
    letGoGuard();
    xl.stop();
    unfollow?.();
    endChart();
    chart = null;
    o.onBalance?.(null);
  }

  return {
    el,
    setSymbol,
    symbol: () => k.symbol,
    setGroupBadge(badge) {
      activeGroupId = badge?.id ?? null;
      el.classList.toggle("dt-focused", Boolean(badge?.active));
      if (!badge) {
        groupBadge.hidden = true;
        groupBadge.textContent = "";
        groupBadge.className = "dt-tile-badge";
        grpAddBtn.hidden = false;
        return;
      }
      grpAddBtn.hidden = true;
      groupBadge.hidden = false;
      groupBadge.textContent = badge.name;
      groupBadge.className = `dt-tile-badge c-${badge.color}${badge.active ? " is-active" : ""}`;
    },
    setFloating(floating) {
      floatBtn.textContent = floating ? "↙ Dock" : FLOAT;
      floatBtn.title = floating ? "Dock tile back into grid" : "Undock tile (float freely)";
      floatBtn.setAttribute("aria-label", floating ? `Dock tile ${o.index + 1}` : `Undock tile ${o.index + 1}`);
      floatBtn.setAttribute("aria-pressed", String(floating));
      bigBtn.hidden = floating;
    },
    setBig(big) {
      el.classList.toggle("dt-big", big);
      bigBtn.textContent = big ? "⤡ Normal size" : "⤢ Big chart";
      bigBtn.title = big ? "Put this tile back to its usual size" : "Make this chart fill the window and the order area smaller";
      bigBtn.setAttribute("aria-pressed", String(big));
    },
    fitChart: () => {
      if (!gone) chart?.fit?.();
    },
    inPlay: () => !gone && (busy || inPlay()),
    previewed: () => !gone && (held !== null || asking || replacing || (endedLine !== null && out.contains(endedLine))),
    showOrder,
    side: () => (sheet && !gone && !sheet.hidden ? (sheet.dataset.side as Side) : null),
    getDragHandle: () => headEl,
    kept: keptNow,
    sending: () => {
      const s = own.sending;
      return s.length ? s.map((p) => `${p.who} · ${p.words}`).join("; ") : null;
    },
    drop(why: string) {
      if (gone) return;
      const had = held !== null;
      void stale(why);
      if (had) endedLine = out.firstElementChild;
      tg?.refresh();
    },
    check() {
      if (gone) return;
      if (actNow() !== lastAct) heard();
      own.check();
    },
    listAccounts: () => {
      if (!gone) paintAccounts();
    },
    dispose,
  };
}
