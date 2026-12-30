import { askText, askYes } from "../asknow";
import { get, post, errorOf } from "../api";
import { dataTime, relVolTier, SECOND_CHART_VIEW, START_VIEW, volumeWords } from "../chartdata";
import { clock, money, price, shares as fmtShares, nyTime } from "../fmt";
import { haltChip, haltList } from "../halts";
import { addAbout, addButton, inOrder, onPicks } from "../picks";
import { recordAbout, recordDot } from "../record";
import { rowMore, stockAt } from "../stockmenu";
import { aggregateHoldings, type HoldingRow } from "../accountsLayout";
import { holdingsTable, modeCell, moneyCols, moneyPart } from "./accounts";
import { escForOther, placeFullChart, setFullChart } from "../fullchart";
import { fitNow, fitRow, fold, moreButton, h, num, note, clear, hint, wpanel } from "../ui";
import { oddWords, setOdd } from "../topmore";
import { alpacaStatus, chartView, moomooStatus, schwabStatus, sourceOf, webullStatus, type AlpacaStatus, type ChartState, type ChartView, type SchwabStatus, type WebullStatus } from "../chart";
import { CHART_GRID_PRESETS, buildChartGridDoc, detectChartGrid, gridLinkForIndex, type ChartGridId } from "../chartgrid";
import { encodeCompactSettings, isEmptyPartialSettings, loadGlobalChartSettings, type PartialChartSettings } from "../chartsettings";
import { ticketPath } from "../command";
import { schwabTicketPath } from "./schwabticket";
import { BROKER_EVENT, getActiveBroker, onActiveBroker, type ActiveBroker } from "../activeBroker";
import { onAccounts, type Acct } from "../money";
import { webullKey } from "../acctshown";
import { level2Panel, type Level2Tab } from "../panels/level2";
import { quickTradePanel } from "../panels/quicktrade";
import { aimPad } from "../padpress";
import { botCmdPanel, type BotCmdMode } from "../panels/botcmd";
import { orderEntryPanel } from "../panels/orderentry";
import { quotesPanel } from "../panels/quotes";
import {
  ORDERS_CHANGED_EVENT,
  QUICK_SELL_EVENT,
  attachChartOrders,
  emitOrdersChanged,
  fmtMarkPx,
  fmtMarkQty,
  sameOrderSym,
  type QuickSellDetail,
} from "../chartOrders";
import { askWithPrepare, kalshiCancelAsk, maybeThere, readSchwab, rowWords, schwabCancelAsk, showIn, takesCancel, ticketApi, ticketCancelAsk, workWords } from "../brokercancel";
import { ticketWords } from "../stageorder";
import { QUASI_EVENT, effectiveStopPrice, effectiveTargetPrice, loadQuasiRules } from "../quasistops";
import { newsView } from "../news";
import { claudeView } from "../claude";
import { TAKE_HELP, ibkrStatusWords, markWords, modeWord, stepBusy, takeStep, type WorkingOrder } from "../ibkrticket";
import { CancelCells, asWorkingOrder, ownCancelAsk, type CancelAsk } from "../cancelcells";
import { orderBox } from "../orderbox";
import { paintOptions, leftOut } from "../optionrows";
import {
  DOCK_BUS,
  DOCK_COMMITTED_CAP,
  DOCK_COMMIT_MS,
  DOCK_TTL_MS,
  LINK_COLOR,
  FIT_FROM,
  fitWindow,
  ORDER_LINK,
  stockWindow,
  toOrderWindow,
  dayDesk,
  DAY_LINKS,
  SET_STOCK,
  WINDOW_ID,
  bus,
  chartParams,
  chartStateOf,
  claimDockRequest,
  hasDockLocks,
  lastLinkSymbol,
  linkControl,
  linkParam,
  openHead,
  openWindow,
  params,
  popOut,
  randomDockId,
  rememberLinkSymbol,
  setParams,
  symbolParam,
  withParams,
} from "../windows";
import {
  AREA_LINKS,
  BUILT_INS,
  HOME,
  PANELS_MAX,
  PANEL_TYPES,
  REGISTRY,
  TABS_MAX,
  UNREAD_WORDS,
  activeTabOf,
  builtInNamed,
  cacheLayouts,
  cachedLayouts,
  cleanState,
  copyDoc,
  decodeArea,
  encodeArea,
  findName,
  gridCss,
  layoutWords,
  marksOf,
  nextTabId,
  placeUnder,
  projectWorkspaceBudget,
  readLayout,
  reconcileArea,
  removeAreaFromDoc,
  resizeTracks,
  savedOf,
  splitAreaInDoc,
  structureOf,
  structureOfNoLock,
  keepSizes,
  withSizes,
  syncArea,
  totalPanels,
  trackMins,
  validateActivePanelsBudget,
  type ActivePanelSpec,
  type Area,
  type AreaLink,
  type AreaTab,
  type BrokerAvailability,
  type BudgetRefusal,
  type LayoutDoc,
  type Marks,
  type PanelCost,
  type PanelType,
  type Saved,
  type ServerBudget,
  type SplitSide,
} from "../layouts";
import { BOXED, DAY_TRADE, STOCK, boxCss, drop, fromShares, grow, halve, readKept, seed, toShares, withCharts, writeKept, type Boxes } from "../boxes";
import { BOX_BUSY, layoutControl } from "./layoutlib";
import { linkChip as makeLinkChip, linkMenu, paintLinkChip, paintLinkDot, type LinkChip } from "../linkmenu";
import { keyOf, say as remark } from "../notices";
import { openPanelCatalog } from "./panelcat";
import { watchRow } from "../watchrow";
import { pageTape, type WatchTape } from "../watchTape";

export const LOCKED_WORDS = "Layout is locked: unlock to change panels.";

const REBUILD_WAITS_NOW = "An order box opened: the layout was not changed.";
const REBUILD_WAITS = "The layout changes when the order box is closed.";

export const POLL_MS = 10_000;
export const QUOTES_MS = 15_000;
const SYMBOL_KEY = "ws.symbol";
const LIST_KEY = "ws.list";
const WL_SRC_KEY = "ws.list.source";

export { wpanel };

export function changeCell(change: unknown, pct: unknown): HTMLElement {
  if (typeof change !== "number" || !Number.isFinite(change)) return h("span", { class: "dim" }, "—");
  const up = change > 0;
  const flat = change === 0;
  const arrow = flat ? "■" : up ? "▲" : "▼";
  const p = typeof pct === "number" && Number.isFinite(pct) ? ` ${Math.abs(pct).toFixed(2)}%` : "";
  return h("span", { class: flat ? "" : up ? "up" : "down" }, `${arrow} ${Math.abs(change).toFixed(2)}${p}`);
}

export function sideCell(side: unknown): HTMLElement {
  const s = String(side ?? "").toUpperCase();
  if (s === "BUY") return h("span", { class: "up" }, "▲ BUY");
  if (s === "SELL") return h("span", { class: "down" }, "▼ SELL");
  return h("span", { class: "dim" }, "—");
}

export interface AlertNoteOpts {
  bots?: boolean;
  ibkr?: boolean;
}

const gatewayWords = (d: any, showBots: boolean) => `IBKR Gateway is not answering: ${d.connection.problem ?? "no answer"}.${showBots ? " The books show what was booked before." : ""}`;
const gatewayOut = (d: any) => d.connection && !d.connection.ok && !d.connection.checking;
/** Something is held or working there. */
const heldAtIbkr = (d: any) => Boolean(d.orders?.length || (d.books ?? []).some((b: any) => b.positions?.length));

/** What is said once and then kept in the log, by its key. */
export function deskRemarks(d: any, opts: AlertNoteOpts = {}): [key: string, words: string][] {
  const out: [string, string][] = [];
  if (opts.ibkr !== false && gatewayOut(d) && !heldAtIbkr(d)) out.push(["ibkr.gateway", gatewayWords(d, opts.bots !== false)]);
  if (d.disk && d.disk.state === "warn") out.push(["disk.low", `The disk runs low: ${Number(d.disk.free_gb).toFixed(1)} GB free.`]);
  if (opts.bots === false) return out;
  if (d.bars_problem) out.push(["bots.daily-bars", `Daily bars cannot be read since ${nyTime(d.bars_problem.since)}. ${d.bars_problem.words}`]);
  for (const t of d.settings_notes ?? []) out.push([keyOf("settings", String(t).split(" ").slice(0, 3).join(" ")), t]);
  for (const [name, why] of Object.entries(d.refused ?? {})) out.push(["bots.refused", `${name} is not trading: ${why}`]);
  for (const b of d.books ?? []) if (b.overdraft_words) out.push(["bots.overdraft", `${b.strategy}: ${b.overdraft_words}`]);
  return out;
}

/** What stays in view while it is true. */
export function alertNotes(d: any, opts: AlertNoteOpts = {}): HTMLElement[] {
  const showBots = opts.bots !== false;
  const out: HTMLElement[] = [];
  if (showBots && d.pause) out.push(h("p", { class: "note warn" }, num("PAUSE", "The bots open nothing new. Exits and your own trades still go through.", "warn")));
  if (opts.ibkr !== false && gatewayOut(d) && heldAtIbkr(d)) out.push(note(gatewayWords(d, showBots), "bad"));
  if (d.disk && !["ok", "warn"].includes(d.disk.state)) out.push(h("p", { class: "note bad" }, num("Disk full.", `${Number(d.disk.free_gb).toFixed(1)} GB free. ${d.disk.src}`), " No new entry is sent until there is room."));
  if (showBots) {
    for (const x of d.halts ?? []) out.push(h("p", { class: "note bad" }, num(`${x.strategy} halted`, x.src), `: ${x.reason}: ${x.detail} (since ${nyTime(x.since)})`));
  }
  return out;
}

function booksBody(d: any): HTMLElement {
  const rows = (d.books ?? []).map((b: any) =>
    h(
      "tr",
      {},
      h("td", { class: "sym" }, String(b.strategy).toUpperCase()),
      b.strategy === "claude"
        ? h("td", { class: "dim" }, "COMING · OWN BOOK")
        : h("td", { class: "cyan" }, num(`${String(d.mode).toUpperCase()} · ${String(b.autonomy ?? "").toUpperCase()}`, b.autonomy_src)),
      h("td", { class: "r" }, num(money(b.value), b.value_src), " ", leftOut(b.strategy, "panel 4")),
    ),
  );
  const next = (d.plans ?? []).flatMap((p: any) => [
    ...(p.intents ?? []).map((i: any) =>
      h(
        "li",
        {},
        h("span", { class: "sym" }, String(p.strategy).toUpperCase()),
        " ",
        sideCell(i.side),
        " ",
        num(fmtShares(i.shares), i.shares_src),
        ` ${i.symbol} ≈ `,
        num(money(i.value), i.price_src),
        h("div", { class: "dim why" }, p.src ? num(p.text, p.src, "prose") : p.text),
      ),
    ),
    ...(!(p.intents ?? []).length ? [h("li", {}, h("span", { class: "sym" }, String(p.strategy).toUpperCase()), h("div", { class: "dim why" }, p.refused ? `Not trading: ${p.refused}` : p.text))] : []),
    ...(p.instructions ?? []).map((x: any) =>
      h("li", { class: "instr" }, h("span", { class: "sym" }, String(p.strategy).toUpperCase()), " ", num(`INSTRUCTION ${x.id}`, x.src), h("div", { class: "why" }, `${x.words} · given by ${x.given_by}`)),
    ),
  ]);
  const session = d.plans?.[0]?.session;
  return h(
    "div",
    {},
    h("table", { class: "dense" }, h("thead", {}, h("tr", {}, h("th", {}, "BOOK"), h("th", {}, "MODE · AUTONOMY"), h("th", { class: "r" }, "VALUE"))), h("tbody", {}, ...rows)),
    h("h3", {}, session ? `NEXT · ${session} OPEN` : "NEXT"),
    next.length ? h("ul", { class: "next" }, ...next) : h("p", { class: "dim" }, "Nothing saved for the next open yet."),
    h("p", {}, h("a", { href: "/books", "data-nav": "1" }, "BOOKS IN FULL →")),
  );
}

function symCell(sym: unknown, pick?: (s: string) => void): HTMLElement {
  const s = String(sym ?? "");
  return h("td", { class: "sym" }, pick && s ? h("button", { type: "button", class: "link sym", onclick: () => pick(s), "aria-label": `Show ${s} in the chart` }, s) : s);
}

export function cancellable(o: any): boolean {
  return o.book === "me" && typeof o.order_ref === "string" && o.state === "working" && (o.mode === "paper" || o.mode === "live");
}

function cancelCell(o: any, cells?: CancelCells): HTMLElement {
  if (!cells || o.book !== "me" || typeof o.order_ref !== "string") return h("td", { class: "cx-cell" });
  return h("td", { class: "cx-cell" }, cancellable(o) ? cells.cell(ownCancelAsk(asWorkingOrder(o), o.mode)) : cells.said(`${o.mode}:${o.order_ref}`));
}

export function cancelAllMine(rows: any[], cells: CancelCells): HTMLElement | null {
  const mine = rows.filter(cancellable);
  if (mine.length < 2 && !cells.allActive()) return null;
  return cells.allCell(mine.map((o) => ownCancelAsk(asWorkingOrder(o), o.mode)), "Cancel all mine", "of your stock orders");
}

function ordersBody(d: any, pick?: (s: string) => void, cells?: CancelCells, onTake?: (o: any) => void): HTMLElement {
  const orders = d.orders ?? [];
  const when = (w: unknown) => (typeof w === "string" && /T/.test(w) ? nyTime(w) : String(w ?? "—"));
  const oTable = orders.length
    ? h(
        "div",
        { class: "scroll-x" },
        h(
          "table",
          { class: "dense" },
          h("thead", {}, h("tr", {}, ...["", "WHEN", "BOOK", "SIDE", "QTY", "SYMBOL", "TYPE", "STATE", "WHY", ""].map((t, i) => h("th", { class: i === 0 ? "cx-cell" : null }, t)))),
          h(
            "tbody",
            {},
            ...orders.map((o: any) =>
              h(
                "tr",
                {},
                cancelCell(o, cells),
                h("td", { class: "dim" }, when(o.when)),
                h("td", { class: `sym${o.mode === "live" ? " bad" : ""}` }, String(o.book).toUpperCase() + (o.mode && d.mode && o.mode !== d.mode ? ` · ${String(o.mode).toUpperCase()}` : "")),
                h("td", {}, sideCell(o.side)),
                h("td", { class: "r" }, num(fmtShares(o.shares), o.src)),
                symCell(o.symbol, pick),
                h("td", { class: "dim" }, `${String(o.instrument).toUpperCase()} · ${String(o.order_kind).toUpperCase()}`),
                h(
                  "td",
                  { class: "cyan state", title: [String(o.state).toUpperCase(), ibkrStatusWords(o)].filter(Boolean).join(" · ") },
                  String(o.state).toUpperCase(),
                  ibkrStatusWords(o) ? h("span", { class: "ibkr-status dim", title: o.ibkr_status.src }, ibkrStatusWords(o)) : null,
                ),
                h("td", { class: "dim wrap" }, o.reason),
                h(
                  "td",
                  {},
                  markWords(o) ? h("span", { class: "differs", title: o.price_differs.src }, markWords(o)) : null,
                  onTake && cancellable(o) && markWords(o) ? h("button", { type: "button", class: "mini", onclick: () => onTake(o) }, "Take IBKR's price") : null,
                ),
              ),
            ),
          ),
        ),
      )
    : h("p", { class: "dim" }, "No orders yet, and nothing saved for the next open.");
  const positions = (d.books ?? []).flatMap((b: any) => (b.positions ?? []).map((p: any) => ({ ...p, book: b.strategy })));
  const pTable = positions.length
    ? h(
        "div",
        { class: "scroll-x" },
        h(
          "table",
          { class: "dense" },
          h("thead", {}, h("tr", {}, ...["BOOK", "SYMBOL", "SHARES", "AVG", "LAST CLOSE", "HELD BY"].map((t) => h("th", {}, t)))),
          h(
            "tbody",
            {},
            ...positions.map((p: any) =>
              h(
                "tr",
                {},
                h("td", { class: "sym" }, String(p.book).toUpperCase()),
                symCell(p.symbol, pick),
                h("td", { class: "r" }, num(fmtShares(p.shares), p.src)),
                h("td", { class: "r" }, num(price(p.avg_price), p.src)),
                h("td", { class: "r" }, num(price(p.last_close), p.last_close_src)),
                h("td", { class: "dim wrap" }, p.reason),
              ),
            ),
          ),
        ),
      )
    : h("p", { class: "dim" }, "No positions in any book.");
  cells?.done();
  const all = cells ? cancelAllMine(orders, cells) : null;
  return h("div", {}, all, oTable, h("h3", {}, "POSITIONS"), pTable);
}

export interface DeskPoll {
  head: HTMLElement;
  /** The "?" with the time of the last read: in the head until a page puts it elsewhere. */
  fresh: HTMLElement;
  ready: Promise<void>;
  stop(): void;
  repaintAlerts?: () => void;
}

export function deskPoll(root: HTMLElement, onData: (d: any) => void, alertOpts?: () => AlertNoteOpts): DeskPoll {
  let lastOk = 0;
  let lastData: any = null;
  let lastErr: string | null = null;
  const alerts = h("div", { class: "ws-alerts one-line", "aria-live": "polite" });
  const status = h("span", { class: "ws-status dim" });
  const fresh = hint("", "the refresh");
  fitRow(alerts);
  const head = h("div", { class: "ws-head" }, alerts, status, fresh);
  // One button for good, so a refresh neither closes what it opened nor takes the focus.
  const more = moreButton(alerts, "Alerts");
  const showAlerts = (...notes: HTMLElement[]) => {
    for (const n of [...alerts.children]) if (n !== more) n.remove();
    if (!notes.length) more.remove();
    else if (!more.isConnected) alerts.append(more);
    // On one line what is wrong comes first.
    const red = (n: HTMLElement) => Number(n.classList.contains("bad"));
    alerts.prepend(...notes.sort((a, b) => red(b) - red(a)));
    fitNow(alerts);
    placeFullChart();
  };

  function paintAlertsNow() {
    if (lastErr || !lastData) return;
    showAlerts(...alertNotes(lastData, alertOpts?.()));
    for (const [key, words] of deskRemarks(lastData, alertOpts?.()))
      remark(key, words, { still: () => root.isConnected && deskRemarks(lastData, alertOpts?.()).some((x) => x[0] === key) });
  }

  async function poll() {
    const r = await get("/api/workspace");
    const err = errorOf(r);
    if (err) {
      lastErr = err;
      // With an earlier read on the screen its own mark says it.
      if (lastOk) remark("desk.read", "The books and orders could not be read again. The last ones stay, marked STALE.", { still: () => root.isConnected && lastErr !== null });
      else showAlerts(note(err, "bad"));
    } else {
      const d = r.data;
      lastOk = Date.now();
      lastErr = null;
      lastData = d;
      paintAlertsNow();
      onData(d);
      window.dispatchEvent(new CustomEvent("station:desk", { detail: d }));
      window.dispatchEvent(new CustomEvent("station:clock", { detail: d.clock }));
      window.dispatchEvent(new CustomEvent("station:conn", { detail: d.connection }));
    }
    stale();
  }

  function stale() {
    if (!lastOk) return clear(status, "");
    const age = Date.now() - lastOk;
    const t = new Date(lastOk).toLocaleTimeString("en-US", { timeZone: "America/New_York", hour12: false });
    clear(status, age > 3 * POLL_MS ? h("span", { class: "bad" }, `STALE · last read ${t} NY`) : null);
    fresh.querySelector(".hint-tip")!.textContent = `Updated ${t} New York; the books and orders refresh every ${POLL_MS / 1000} s, without a reload.`;
  }

  const timers = [
    setInterval(() => {
      if (typeof document === "undefined" || typeof window === "undefined" || !root.isConnected) return stop();
      if (!document.hidden) poll();
    }, POLL_MS),
    setInterval(() => {
      if (typeof document === "undefined" || typeof window === "undefined") return stop();
      stale();
    }, 5_000),
  ];
  function stop() {
    timers.forEach(clearInterval);
  }
  return { head, fresh, ready: poll(), stop, repaintAlerts: paintAlertsNow };
}

export function booksPanel(): { el: HTMLElement; set: (d: any) => void } {
  const host = h("div", {}, h("p", { class: "dim" }, "Reading the books…"));
  return { el: wpanel(2, "BOOKS", "books", [], host), set: (d) => clear(host, booksBody(d)) };
}

type OrderStatusFilter = "working" | "filled" | "canceled" | "partial" | "all";

interface UnifiedOrderRow {
  key: string;
  id: number | string | null;
  broker: string;
  live: boolean;
  /** The account the row names, or null when it names none. */
  account: string | null;
  /** The account in words, where the row's own list says it. */
  acct?: string;
  symbol: string;
  side: string;
  totalQty: number | null;
  filledQty: number | null;
  limitPrice: number | null;
  stopPrice: number | null;
  fillPrice: number | null;
  orderType: string;
  filledTime: string;
  placedTime: string;
  /** When it was placed, as the broker's list gives it. */
  placed: string | null;
  statusWord: string;
  bucket: Exclude<OrderStatusFilter, "all">;
  working: boolean;
  /** The question its Cancel asks; null where this app cannot name the order to the broker. */
  ask: CancelAsk | null;
}

function shortTime(raw: unknown): string {
  if (!raw || typeof raw !== "string") return "—";
  const d = new Date(raw);
  if (Number.isNaN(d.getTime())) return raw.slice(0, 16);
  try {
    return d.toLocaleTimeString("en-US", { timeZone: "America/New_York", hour12: false, hour: "2-digit", minute: "2-digit", second: "2-digit" });
  } catch {
    return raw.slice(11, 19) || raw;
  }
}

function classifyOrder(status: string, state: string, working: boolean, totalQty: number | null, filledQty: number | null): Exclude<OrderStatusFilter, "all"> {
  const s = `${status} ${state}`.toLowerCase();
  if (filledQty !== null && totalQty !== null && filledQty > 0 && filledQty < totalQty && (working || s.includes("partial"))) return "partial";
  if (s.includes("partial")) return "partial";
  if (working) return "working";
  if (s.includes("cancel") || s.includes("reject") || s.includes("refus") || s.includes("expir") || s.includes("fail")) return "canceled";
  if (s.includes("fill")) return "filled";
  if (s.includes("working") || s.includes("new") || s.includes("open") || s.includes("pending") || s.includes("sent")) return "working";
  return "filled";
}

/** What a row of any broker's list has when that list does not say more. */
const PLAIN_ROW = { account: null, filledQty: null, limitPrice: null, stopPrice: null, fillPrice: null, filledTime: "—", placedTime: "—", placed: null, ask: null };
const numOf = (v: unknown): number | null => (v !== null && v !== undefined && v !== "" && Number.isFinite(Number(v)) ? Number(v) : null);

function parseOrderRows(broker: ActiveBroker, live: boolean, data: any): UnifiedOrderRow[] {
  const out: UnifiedOrderRow[] = [];
  const seenKey = new Set<string>();
  const rawList: any[] = broker === "schwab" ? [...(data?.working ?? []), ...(data?.today ?? [])] : Array.isArray(data?.orders) ? data.orders : [];
  const ownBroker = broker === "webull" || broker === "alpaca" ? broker : null;
  // Alpaca has one account in each mode: a row names it only when it is another one than now.
  const named = (r: any): string | null =>
    broker === "schwab" ? (data?.account?.key ?? null) : broker === "webull" ? (r?.account_id ?? null) : r?.account_key && data?.account?.key && r.account_key !== data.account.key ? r.account_key : null;

  for (const r of rawList) {
    const id = r?.id ?? null;
    const key = `${broker}:${live}:${String(id ?? Math.random())}`;
    if (seenKey.has(key)) continue;
    seenKey.add(key);
    const sym = String(r?.symbol ?? "").toUpperCase();
    if (!sym) continue;
    const totalQty = numOf(r?.qty ?? r?.quantity ?? r?.total_qty);
    const filledQty = numOf(r?.filled_qty ?? r?.filled) ?? 0;
    const limitPrice = numOf(r?.limit_price ?? r?.price);
    const status = String(r?.status ?? "");
    const state = String(r?.state ?? status);
    const isWorking = broker === "schwab" ? r?.cancelable === true || (!["FILLED", "CANCELED", "REJECTED", "EXPIRED"].includes(status.toUpperCase())) : r?.working === true;
    const bucket = classifyOrder(status, state, isWorking || maybeThere(r), totalQty, filledQty);
    const placed = r?.created_at ?? r?.entered ?? null;
    out.push({
      key,
      id,
      broker,
      live,
      account: named(r),
      symbol: sym,
      side: String(r?.side ?? r?.instruction ?? "").toUpperCase(),
      totalQty,
      filledQty,
      limitPrice,
      stopPrice: numOf(r?.stop_price),
      fillPrice: numOf(r?.filled_avg_price ?? r?.fill_price),
      orderType: String(r?.order_type ?? (limitPrice !== null ? "LIMIT" : "MARKET")).toUpperCase(),
      filledTime: bucket === "filled" || bucket === "partial" ? shortTime(r?.answered_at ?? r?.closed ?? r?.read_at) : "—",
      placedTime: shortTime(placed),
      placed,
      statusWord: (state || status || bucket).toUpperCase(),
      bucket,
      working: isWorking,
      ask:
        broker === "schwab"
          ? r?.cancelable === true && data?.account?.key
            ? schwabCancelAsk(r, data.account.key)
            : null
          : ownBroker && takesCancel(broker, live, r)
            ? ticketCancelAsk({ broker: ownBroker, live, id, words: rowWords(r) })
            : null,
    });
  }

  return out;
}

/** The key of a row's account on the Accounts page. */
const rowAcct = (r: UnifiedOrderRow) =>
  r.broker === "schwab" ? `schwab:${r.account}` : r.broker === "webull" ? webullKey(r.live, String(r.account)) : `${r.broker}:${r.live ? "live" : r.broker === "kalshi" ? "demo" : "paper"}`;

/** The working orders on the Accounts cards that no ticket row stands for, as those sent from outside the app. */
function cardOrderRows(broker: string, accts: Acct[] | null, rows: UnifiedOrderRow[]): UnifiedOrderRow[] {
  if (broker !== "webull" && broker !== "alpaca") return [];
  return (accts ?? [])
    .filter((a) => a.broker.toLowerCase() === broker)
    .flatMap((a) =>
      (a.working ?? [])
        // One of the app's own with no id has just ended, and its ticket row says so.
        .filter((w) => (typeof w.id === "number" ? !rows.some((r) => r.broker === broker && r.live === a.live && r.id === w.id) : !w.ours))
        .map((w, i) => ({
          ...PLAIN_ROW,
          key: `acct:${a.key}:${i}`,
          id: w.id ?? null,
          broker,
          live: a.live,
          acct: a.label,
          symbol: String(w.symbol ?? "").toUpperCase(),
          side: String(w.side ?? "").toUpperCase(),
          totalQty: w.qty ?? null,
          filledQty: w.filled ?? 0,
          limitPrice: typeof w.price === "number" ? w.price : null,
          orderType: String(w.kind || "LIMIT").toUpperCase(),
          statusWord: String(w.status ?? "WORKING").toUpperCase(),
          bucket: "working" as const,
          working: true,
          ask: typeof w.id === "number" ? ticketCancelAsk({ broker, live: a.live, id: w.id, words: workWords(w), where: a.label }) : null,
        })),
    );
}

/** Your own and the bots' orders at IBKR, as the desk's list has them. */
function ibkrOrderRows(d: any): UnifiedOrderRow[] {
  return (d?.orders ?? [])
    // One only planned for the next open has no account yet.
    .filter((o: any) => o.mode === "paper" || o.mode === "live")
    .map((o: any, i: number) => {
      const state = String(o.state ?? "");
      const working = ["working", "sending", "unknown"].includes(state);
      return {
        ...PLAIN_ROW,
        key: `ibkr:${o.order_ref ?? i}`,
        id: o.order_ref ?? null,
        broker: "ibkr",
        live: o.mode === "live",
        acct: o.book === "me" ? "IBKR" : `IBKR ${String(o.book).toUpperCase()}`,
        symbol: String(o.symbol ?? "").toUpperCase(),
        side: String(o.side ?? "").toUpperCase(),
        totalQty: numOf(o.shares),
        limitPrice: numOf(o.limit_price),
        stopPrice: numOf(o.stop_price),
        orderType: String(o.order_kind ?? "").toUpperCase(),
        placed: /T/.test(String(o.when)) ? o.when : null,
        statusWord: state.toUpperCase(),
        bucket: classifyOrder(state, "", working, null, null),
        working,
        ask: cancellable(o) ? ownCancelAsk(asWorkingOrder(o), o.mode) : null,
      };
    });
}

function kalshiOrderRows(d: any): UnifiedOrderRow[] {
  const live = d?.site === "live";
  return (d?.orders ?? []).map((o: any) => {
    // "BUY YES 5 @ 41¢"
    const [side, yes, , , cents] = String(o.words ?? "").split(" ");
    return {
      ...PLAIN_ROW,
      key: `kalshi:${o.order_id}`,
      id: o.order_id,
      broker: "kalshi",
      live,
      symbol: `${o.ticker} ${yes}`,
      side,
      totalQty: numOf(o.left),
      orderType: cents ?? "",
      placed: o.created ?? null,
      statusWord: "WORKING",
      bucket: "working" as const,
      working: true,
      ask: kalshiCancelAsk(o, String(d.site)),
    };
  });
}

/** The account an order is in: the one its row names, else the broker's only one of that mode. With more than one and none named, the broker alone. */
function orderAccount(r: UnifiedOrderRow, accts: Acct[] | null): string {
  if (r.acct) return r.acct;
  const all = (accts ?? []).filter((a) => a.broker.toLowerCase() === r.broker && a.live === r.live);
  const it = r.account ? all.find((a) => a.key.endsWith(`:${r.account}`)) : all.length === 1 ? all[0] : null;
  return it?.label ?? `${ticketWords(r.broker, null)}${r.account ? ` …${r.account.slice(-4)}` : ""}`;
}

/** The stop and the target the browser watches for an order's symbol. They go where Quick Trade sends when they fire. */
function ruleRows(symbol: string): UnifiedOrderRow[] {
  return loadQuasiRules()
    .filter((q) => q.state === "armed" && sameOrderSym(q.symbol, symbol))
    .flatMap((q) => {
      const row = { ...PLAIN_ROW, id: null, broker: "", live: false, acct: "Quick Trade", symbol: q.symbol, side: q.side === "LONG" ? "SELL" : "BUY", totalQty: q.qty, filledQty: 0, placedTime: "ARMED", bucket: "working" as const, working: false };
      const stop = effectiveStopPrice(q);
      const target = effectiveTargetPrice(q);
      return [
        ...(stop !== null ? [{ ...row, key: `${q.id}:sl`, stopPrice: stop, orderType: q.stopMode.startsWith("trail") ? "TRAIL" : "STOP", statusWord: "24H SL" }] : []),
        ...(target !== null ? [{ ...row, key: `${q.id}:tp`, limitPrice: target, orderType: "LMT", statusWord: "24H TP" }] : []),
      ];
    });
}

interface OrderCol {
  title: string;
  right?: boolean;
  cell: (r: UnifiedOrderRow) => HTMLElement;
}

function orderCols(whole: boolean, accts: Acct[] | null, pick?: (s: string) => void, onCancel?: (a: CancelAsk) => void): OrderCol[] {
  const col = (title: string, words: (r: UnifiedOrderRow) => string, cls: (r: UnifiedOrderRow) => string = () => "", right = false): OrderCol => ({
    title,
    right,
    cell: (r) => h("td", { class: `${right ? "r " : ""}${cls(r)}` }, words(r)),
  });
  const px = (v: number | null) => (v !== null ? fmtMarkPx(v) : "");
  const count = (v: number | null) => (v !== null ? fmtMarkQty(v) : "—");
  const sell = (r: UnifiedOrderRow) => r.side.includes("SELL");
  const dim = () => "dim small";
  const status: OrderCol = {
    title: "Status",
    right: !whole,
    cell: (r) =>
      h(
        "td",
        { class: `${whole ? "small" : "r"}${r.bucket === "partial" || /REJECT|REFUS|FAIL|UNCLEAR|UNKNOWN|SENDING/.test(r.statusWord) ? " warn" : r.bucket === "canceled" ? " dim" : ""}` },
        whole ? r.statusWord : /^(NEW|ACCEPTED|SUBMITTED)$/.test(r.statusWord) ? "Working" : sentence(r.statusWord),
        r.ask && onCancel ? h("button", { type: "button", class: "mini ob-qbtn", title: "Cancel this working order", onclick: () => onCancel(r.ask!) }, "Cancel") : null,
        r.working && !r.ask && r.broker !== "schwab" && !(r.broker === "ibkr" && r.acct !== "IBKR") ? ` · cancel it at ${ticketWords(r.broker, null)}` : null,
      ),
  };
  const first: OrderCol[] = [
    { title: "Symbol", cell: (r) => symCell(r.symbol, pick) },
    col("Account", (r) => orderAccount(r, accts)),
    { title: "Mode", cell: (r) => (r.broker ? modeCell({ live: r.live, mode: r.broker === "kalshi" ? "demo" : "paper" }) : h("td", { class: "dim" }, "—")) },
    col("Side", (r) => (sell(r) ? "Sell" : "Buy"), (r) => (sell(r) ? "down" : "up"), !whole),
  ];
  if (!whole)
    return [
      ...first,
      col("Qty", (r) => `${count(r.totalQty)}${r.bucket === "partial" ? ` (${count(r.filledQty)} filled)` : ""}`, undefined, true),
      col("Limit", (r) => (r.limitPrice !== null ? px(r.limitPrice) : r.stopPrice !== null ? `stop ${px(r.stopPrice)}` : sentence(r.orderType)), undefined, true),
      col("Filled at", (r) => px(r.fillPrice), undefined, true),
      col("Time", (r) => (r.placed ? clock(r.placed, false).toUpperCase() : r.placedTime === "ARMED" ? "Armed" : "—"), undefined, true),
      status,
    ];
  return [
    ...first,
    col("Total Qty", (r) => count(r.totalQty), undefined, true),
    col("Filled Qty", (r) => count(r.filledQty), undefined, true),
    col("Limit Price", (r) => px(r.limitPrice), undefined, true),
    col("Stop Price", (r) => px(r.stopPrice), undefined, true),
    col("Order Type", (r) => r.orderType, () => "small"),
    col("Filled Time", (r) => r.filledTime, dim),
    col("Placed Time", (r) => r.placedTime, dim),
    status,
  ];
}
const sentence = (s: string) => (s ? s[0].toUpperCase() + s.slice(1).toLowerCase().replace(/_/g, " ") : "");

function ordersTable(rows: UnifiedOrderRow[], cols: OrderCol[], ruled: (r: UnifiedOrderRow) => UnifiedOrderRow[]): HTMLElement {
  return h(
    "div",
    { class: "scroll-x" },
    h(
      "table",
      { class: "dense ob-table" },
      cols.length === 9 ? moneyCols() : null,
      h("thead", {}, h("tr", {}, ...cols.map((c) => h("th", { class: c.right ? "r" : "" }, c.title)))),
      h(
        "tbody",
        {},
        ...rows.flatMap((r) => [
          h("tr", {}, ...cols.map((c) => c.cell(r))),
          ...ruled(r).map((q) => h("tr", { class: "ob-child-row dim" }, ...cols.map((c) => c.cell(q)))),
        ]),
      ),
    ),
  );
}

/** Some brokers take a counted number of reads a minute, shared with their ticket: theirs are asked once a minute. */
const SLOW_EVERY_MS: Record<string, number> = { schwab: 60_000, kalshi: 60_000 };

/** With `every` the orders of every account at once, for the Money window: those of the brokers and modes it says yes to. */
export function ordersPanel(pick?: (s: string) => void, every?: (broker: string, live: boolean) => boolean): { el: HTMLElement; set: (d: any) => void; redraw: () => void; stop?: () => void } {
  const all = !!every;
  const host = h("div", {}, h("p", { class: "dim" }, "Reading the orders…"));
  const missedHost = h("div", {});
  const told = h("div", { class: "ws-told", "aria-live": "polite" });
  const asked = h("div", { "aria-live": "polite" });
  const stepHost = h("div", {});
  let open: string | null = null;
  let lastDeskData: any = null;
  let accts: Acct[] | null = null;
  /** The keys of the accounts hidden on Setup: no row here is of one. */
  let gone = new Set<string>();
  let acctsAt = Date.now();
  let activeBroker: ActiveBroker = getActiveBroker();
  let explicitView = false;
  let viewMode: "active" | "positions" | "bots" = activeBroker === "ibkr" ? "bots" : "active";
  let statusFilter: OrderStatusFilter = "all";
  /** Each broker's last read, and what of it could not be read, with the reason. */
  const reads = new Map<string, { rows: UnifiedOrderRow[]; missed: [string, string][] }>();
  /** The newest question to each broker: an answer to an older one is dropped. */
  const newest = new Map<string, object>();
  const slowAsked = new Map<string, number>();
  let stopped = false;
  const cells = new CancelCells();
  /** Each Schwab account's last good read. */
  const schwabGood = new Map<string, { view: any; at: string }>();

  function onTake(o: any) {
    if (stepBusy()) return;
    open = o.order_ref;
    const close = () => {
      open = null;
      clear(stepHost);
    };
    const w: WorkingOrder = { order_ref: o.order_ref, side: String(o.side), symbol: o.symbol, shares: Number(o.shares), order_type: String(o.order_type ?? ""), limit_price: o.limit_price };
    clear(
      stepHost,
      takeStep(w, o.mode, {
        tell: (named, answer) => {
          const line = h("div", { class: "ob-told" }, h("strong", {}, `${named} · `), answer, h("button", { type: "button", class: "quiet mini", "aria-label": "Dismiss this line", onclick: () => line.remove() }, "×"));
          told.prepend(line);
        },
        onIdle: close,
        onClose: close,
      }),
    );
  }

  const activeBtn = h("button", { type: "button", class: `mini${viewMode === "active" ? " on" : ""}`, onclick: () => ((explicitView = true), (viewMode = "active"), loadBrokerOrders(), redraw()) }, "Orders (Today)") as HTMLButtonElement;
  const posBtn = h("button", { type: "button", class: "mini", onclick: () => ((explicitView = true), (viewMode = "positions"), redraw()) }, "Positions") as HTMLButtonElement;
  const botsBtn = h("button", { type: "button", class: `mini${viewMode === "bots" ? " on" : ""}`, onclick: () => ((explicitView = true), (viewMode = "bots"), redraw()) }, "Bot Books") as HTMLButtonElement;
  const opts = h("div", {});
  let optsAt = 0;
  const halts = haltList(host);

  const acctsOf = (broker: string) => (accts ?? []).filter((a) => a.broker.toLowerCase() === broker);
  /** The brokers whose orders are asked for: the active one, or each that has an account here. */
  const asking = (): string[] =>
    all ? ["alpaca", "webull", "schwab", "kalshi"].filter((b) => acctsOf(b).some((a) => !(a as { uncounted?: boolean }).uncounted)) : activeBroker === "ibkr" || activeBroker === "moomoo" ? [] : [activeBroker];

  async function readOrders(broker: string, timed: boolean) {
    const slow = SLOW_EVERY_MS[broker];
    if (slow) {
      if (timed && Date.now() - (slowAsked.get(broker) ?? 0) < slow) return;
      slowAsked.set(broker, Date.now());
    }
    const mine = {};
    newest.set(broker, mine);
    const late = () => stopped || newest.get(broker) !== mine;
    const rows: UnifiedOrderRow[] = [];
    const missed: [string, string][] = [];
    if (broker === "schwab") {
      const s = await readSchwab((key) => gone.has(`schwab:${key}`));
      if (late()) return;
      const at = nyTime(new Date().toISOString());
      for (const v of s.views) schwabGood.set(v.account.key, { view: v, at });
      for (const p of s.problems) {
        const [who, ...why] = p.split(" could not be read: ");
        missed.push(why.length ? [`${who} not read`, why.join(" ")] : [p, ""]);
      }
      for (const [key, good] of schwabGood) {
        if (s.keys && !s.keys.includes(key)) schwabGood.delete(key);
        else {
          rows.push(...parseOrderRows("schwab", true, good.view));
          if (!s.views.includes(good.view)) missed.push([`Schwab ${good.view.account.masked ?? ""} below is as read at ${good.at}.`, ""]);
        }
      }
    } else if (broker === "kalshi") {
      const r = await get("/api/kalshi");
      if (late()) return;
      const err = errorOf(r);
      if (err) missed.push(["Kalshi orders not read", err]);
      rows.push(...(err ? (reads.get(broker)?.rows ?? []) : kalshiOrderRows(r.data)));
    } else if (broker === "alpaca" || broker === "webull") {
      const mode = (live: boolean) => acctsOf(broker).some((a) => a.live === live);
      const modes = [true, false].filter((live) => mode(live) || (!all && (!live || !acctsOf(broker).length)));
      for (const live of modes) {
        const r = await get(`${ticketApi(broker, live)}/ticket`);
        if (late()) return;
        const err = errorOf(r);
        if (err) missed.push([`${ticketWords(broker, live)} orders not read`, err]);
        else if (r.data) rows.push(...parseOrderRows(broker, live, r.data));
      }
    }
    reads.set(broker, { rows, missed });
    if (viewMode === "active") redraw();
  }

  function loadBrokerOrders(timed = false) {
    if (stopped || (typeof document !== "undefined" && document.hidden)) return;
    for (const b of asking()) void readOrders(b, timed);
  }

  // The bus tells of a change, not of whose: a slow broker is asked again only for its own.
  const askCancelRow = (a: CancelAsk) =>
    void askWithPrepare(asked, a, () => {
      const own = a.key.split(":")[0];
      if (all && own in SLOW_EVERY_MS) void readOrders(own, false);
      emitOrdersChanged();
    });

  const tabs: [OrderStatusFilter, string][] = [["all", "All"], ["working", "Working"], ["filled", "Filled"], ["canceled", "Canceled"], ["partial", "Partial Filled"]];
  const filterSel = h(
    "select",
    {
      class: "ob-filter",
      "aria-label": "Which orders",
      onchange: () => {
        statusFilter = filterSel.value as OrderStatusFilter;
        redraw();
      },
    },
    ...tabs.map(([id, t]) => h("option", { value: id }, t)),
  ) as HTMLSelectElement;

  const today = (iso: string) => new Date(iso).toLocaleDateString("en-US", { timeZone: "America/New_York" }) === new Date().toLocaleDateString("en-US", { timeZone: "America/New_York" });

  function drawOrders() {
    const from = asking();
    const read = from.flatMap((b) => reads.get(b)?.rows ?? []).filter((r) => !gone.has(rowAcct(r)));
    let rows = [...read, ...from.flatMap((b) => cardOrderRows(b, accts, read)), ...(all ? ibkrOrderRows(lastDeskData) : [])];
    if (every) {
      rows = rows.filter((r) => every(r.broker, r.live) && (r.bucket === "working" || r.bucket === "partial" || !r.placed || today(r.placed)));
      const at = (r: UnifiedOrderRow) => Date.parse(r.placed ?? "") || 0;
      rows.sort((a, b) => Number(b.working) - Number(a.working) || (a.working ? Number(b.live) - Number(a.live) : 0) || at(b) - at(a));
    }
    const counts = { all: rows.length, working: 0, filled: 0, canceled: 0, partial: 0 };
    for (const r of rows) counts[r.bucket]++;
    for (const [i, [id, t]] of tabs.entries()) filterSel.options[i].textContent = `${t} ${counts[id]}`;
    const shown = statusFilter === "all" ? rows : rows.filter((r) => r.bucket === statusFilter);

    // A broker not read stays in view for as long as it is so.
    const missed = from.flatMap((b) => reads.get(b)?.missed ?? []);
    clear(missedHost, missed.length ? h("p", { class: "note warn" }, ...missed.flatMap(([words, why], i) => [i ? " · " : "", why ? num(words, why, "warn") : words])) : null);
    // Each rule once: it is about a symbol, not about one account's order.
    const ruled = new Set<string>();
    const rules = (r: UnifiedOrderRow) => (all && ruled.has(r.symbol) ? [] : (ruled.add(r.symbol), ruleRows(r.symbol)));
    const name = all ? "" : `${activeBroker.toUpperCase()} `;
    clear(
      host,
      shown.length
        ? ordersTable(shown, orderCols(!all, accts, pick, askCancelRow), rules)
        : h(
            "p",
            { class: "dim small" },
            !accts && all
              ? "Reading the orders…"
              : from.some((b) => !reads.has(b)) && all
                ? "Reading the orders…"
                : !all && !acctsOf(activeBroker).length && !rows.length
                  ? `No ${name}account rows yet. Check Accounts or Setup.`
                  : `No ${statusFilter === "all" ? "" : `${statusFilter} `}${name}orders today.`,
          ),
    );
  }

  function drawPositions() {
    const rows = aggregateHoldings(acctsOf(activeBroker)).positions;
    const exit = (r: HoldingRow, fraction: 0.5 | 1, words: string, cls: string) =>
      h("button", { type: "button", class: `mini ob-qbtn ${cls}`, onclick: () => window.dispatchEvent(new CustomEvent<QuickSellDetail>(QUICK_SELL_EVENT, { detail: { fraction, symbol: r.symbol, from: { broker: activeBroker, live: r.live, account: r.acctKey } } })) }, words);
    clear(
      host,
      rows.length
        ? h(
            "div",
            { class: "scroll-x" },
            holdingsTable(rows, (Date.now() - acctsAt) / 1000, (r) => h("button", { type: "button", class: "link sym", onclick: () => pick?.(r.symbol), "aria-label": `Show ${r.symbol} in the chart` }, r.symbol), {
              last: { title: "Quick Exit", cell: (r) => h("td", { class: "r" }, exit(r, 0.5, "50%", "oe-sell-half"), " ", exit(r, 1, "100%", "oe-sell-all")) },
            }),
          )
        : h("p", { class: "dim small" }, `No open ${activeBroker.toUpperCase()} positions.`),
    );
  }

  function redraw() {
    if (all) return drawOrders();
    const hasBrokerAccts = acctsOf(activeBroker).length > 0;
    const showActiveBroker = viewMode === "active" && activeBroker !== "ibkr" && (hasBrokerAccts || explicitView || !lastDeskData);
    const showPositions = viewMode === "positions" && activeBroker !== "ibkr";
    activeBtn.classList.toggle("on", showActiveBroker);
    posBtn.classList.toggle("on", showPositions);
    botsBtn.classList.toggle("on", !showActiveBroker && !showPositions);
    filterSel.hidden = !showActiveBroker;
    if (!showActiveBroker) clear(missedHost);
    if (showPositions || showActiveBroker) {
      clear(stepHost);
      clear(opts);
      return showPositions ? drawPositions() : drawOrders();
    }
    if (!lastDeskData) {
      clear(host, h("p", { class: "dim small" }, "Waiting for bot & IBKR orders…"));
      return;
    }
    clear(host, ordersBody(lastDeskData, pick, cells, onTake));
    if (Date.now() - optsAt > 15_000) {
      optsAt = Date.now();
      void paintOptions(opts);
    }
    if (open && !stepBusy() && !(lastDeskData.orders ?? []).some((o: any) => o.order_ref === open && cancellable(o))) {
      open = null;
      clear(stepHost);
    }
  }

  const offAccts = onAccounts((l) => {
    gone = new Set(l.filter((a) => a.hidden).map((a) => a.key));
    accts = l.filter((a) => !a.hidden);
    acctsAt = Date.now();
    if (all) for (const b of asking()) if (!newest.has(b)) void readOrders(b, true);
    if (all || ((viewMode === "active" || viewMode === "positions") && activeBroker !== "ibkr")) redraw();
  });
  const offBroker = onActiveBroker((b) => {
    if (all) return;
    activeBroker = b;
    newest.clear();
    reads.clear();
    showIn(asked, null);
    viewMode = b === "ibkr" ? "bots" : "active";
    loadBrokerOrders();
    redraw();
  });
  const onQuasi = () => {
    if (all || (viewMode === "active" && activeBroker !== "ibkr")) redraw();
  };
  const onChanged = () => loadBrokerOrders(all);
  if (typeof window !== "undefined") {
    window.addEventListener(QUASI_EVENT, onQuasi);
    window.addEventListener(ORDERS_CHANGED_EVENT, onChanged);
  }
  const orderTimer = setInterval(() => {
    if (all || (viewMode === "active" && activeBroker !== "ibkr")) loadBrokerOrders(true);
  }, 15_000);
  // The accounts' first news may have asked already.
  loadBrokerOrders(all);

  return {
    el: all
      ? moneyPart("Orders today", [filterSel], missedHost, asked, host)
      : wpanel(4, "ORDERS AND POSITIONS", "orders", [h("span", { class: "seg" }, activeBtn, posBtn, botsBtn), filterSel, hint(ORDERS_HELP, "orders")], told, missedHost, asked, cells.told, stepHost, host, opts),
    set: (d) => {
      lastDeskData = d;
      redraw();
    },
    redraw,
    stop: () => {
      stopped = true;
      halts.dispose();
      clearInterval(orderTimer);
      offAccts();
      offBroker();
      if (typeof window !== "undefined") {
        window.removeEventListener(QUASI_EVENT, onQuasi);
        window.removeEventListener(ORDERS_CHANGED_EVENT, onChanged);
      }
    },
  };
}

const ORDERS_HELP =
  "Cancel sits first on your working orders and asks before sending (PAPER or LIVE, REAL MONEY). Cancel all mine cancels multiple in sequence. Bot orders cannot be cancelled here. " + TAKE_HELP;

export interface WatchPanel {
  el: HTMLElement;
  ready: Promise<void>;
  redraw(): void;
  kindOf(sym: string): string;
  listId(): number;
  stop(): void;
  setPaused?(paused: boolean): void;
  setPhase(phase: string | null): void;
}

/** Whose prices a list can be asked for by name; else the program picks Schwab or IBKR. */
type PriceFrom = "alpaca" | "webull" | "moomoo";
const FROM_NAME: Record<PriceFrom, string> = { alpaca: "Alpaca", webull: "Webull", moomoo: "Moomoo" };

export function watchPanel(o: {
  list: number | null;
  symbol: () => string;
  pick: (s: string) => void;
  onList: (id: number) => void;
  onWatchSource?: (src: "alpaca" | "webull" | "moomoo" | "schwab_ibkr") => void;
  tape?: WatchTape | null;
  /** In the Find window: the list's name is its head, and what changes the list is behind it and "+ Add". */
  find?: boolean;
}): WatchPanel {
  let lists: any[] = [];
  let phase: string | null = null;
  let subMode: "list" | "scanner" | "positions" = "list";
  const tape = o.tape === undefined ? pageTape() : o.tape;
  const feeder = {};
  let listId = o.list ?? Number(localStorage.getItem(LIST_KEY) ?? 0);
  let quotes: Record<string, any> = {};
  let viaSchwab = false;
  let scanRows: any[] = [];
  let scanErr: string | null = null;
  let accts: Acct[] | null = null;
  let activeBroker: ActiveBroker = getActiveBroker();

  const listSel = h("select", { "aria-label": "Watchlist" }) as HTMLSelectElement;
  const wlBody = h("div", {});
  const wlMsg = h("p", { class: "small", "aria-live": "polite" });
  const addInput = h("input", { name: "symbol", autocomplete: "off", autocapitalize: "characters", placeholder: "SYMBOL", "aria-label": "Symbol to add", maxlength: "12" }) as HTMLInputElement;
  const addKind = h(
    "select",
    { name: "kind", "aria-label": "Type" },
    h("option", { value: "" }, "TYPE: ASK IBKR"),
    ...["stock", "fund", "option", "future"].map((k) => h("option", { value: k }, k.toUpperCase())),
  ) as HTMLSelectElement;
  const addForm = h("form", { class: "wl-add" }, addInput, addKind, h("button", { type: "submit" }, "ADD")) as HTMLFormElement;
  const newBtn = h("button", { type: "button", class: "mini" }, "NEW LIST");
  const delBtn = h("button", { type: "button", class: "mini" }, "DELETE LIST");
  const srcSel = h(
    "select",
    { "aria-label": "Prices from" },
    h("option", { value: "alpaca" }, "ALPACA"),
    h("option", { value: "webull" }, "WEBULL"),
    h("option", { value: "moomoo" }, "MOOMOO"),
    h("option", { value: "" }, "SCHWAB/IBKR"),
  ) as HTMLSelectElement;
  const storedSrc = localStorage.getItem(WL_SRC_KEY);
  srcSel.value = storedSrc === "alpaca" || storedSrc === "moomoo" || storedSrc === "" ? storedSrc : "webull";
  /** While the list's prices are not as picked: one or two words by its name, and on a press why. */
  let srcOdd: [mark: string, words: string] | null = null;
  const srcMark = h("span", { class: "wl-src" });
  const tapeSel = h("select", { "aria-label": "Tape list", title: "The ticker tape along the bottom" }) as HTMLSelectElement;
  tapeSel.addEventListener("change", () => tape?.select(Number(tapeSel.value) || null));

  const tabBtns = (
    [
      ["list", "Watchlist"],
      ["scanner", "Scanner"],
      ["positions", "Positions"],
    ] as const
  ).map(([k, label]) => {
    const b = h(
      "button",
      {
        type: "button",
        class: `mini${k === "list" ? " on" : ""}`,
        onclick: () => {
          subMode = k;
          for (const [key, btn] of tabBtns) btn.classList.toggle("on", key === k);
          showAdd(k === "list" && !o.find);
          listSel.hidden = k !== "list";
          srcSel.hidden = k !== "list";
          if (k === "scanner") void loadScanner();
          drawList();
        },
      },
      label,
    ) as HTMLButtonElement;
    return [k, b] as const;
  });
  const subTabs = h("div", { class: "seg wl-subtabs", role: "tablist" }, ...tabBtns.map(([, b]) => b));
  const help = hint("Tap a symbol to open its chart. Webull is default when available, with Moomoo or Schwab/IBKR fallback. Outside regular hours the line shows that session's move else the day's change.", "the watchlist");
  const addBtn = h("button", { type: "button", class: "mini", onclick: () => (showAdd(addForm.hidden), addForm.hidden || addInput.focus()) });
  const el = o.find ? findPanel() : wpanel(1, "WATCHLIST", "watch", [subTabs, listSel, srcMark, srcSel, ...(tape ? [tapeSel] : []), newBtn, delBtn], wlBody, addForm, wlMsg);

  function findPanel(): HTMLElement {
    const list = fold([subTabs, listSel, srcSel, newBtn, delBtn, help], "Watchlist", undefined, () => (subMode === "list" ? (current()?.name ?? "Watchlist") : subMode === "scanner" ? "Scanner" : "Positions"));
    return h("section", { class: "panel find-watch", "aria-label": "Watchlist" }, h("div", { class: "hod-nav" }, h("div", { class: "hod-bar-left" }, list.el, srcMark), addBtn), addForm, wlBody, wlMsg);
  }
  /** In Find the form and each row's × come with "+ Add". */
  function showAdd(on: boolean) {
    addForm.hidden = !on;
    addBtn.setAttribute("aria-expanded", String(on));
    addBtn.textContent = on ? "Done" : "+ Add";
  }
  showAdd(!o.find);

  const halts = haltList(wlBody);

  function current(): any | undefined {
    return lists.find((l) => l.id === listId) ?? lists[0];
  }

  function kindOf(sym: string): string {
    for (const l of lists) for (const i of l.items) if (i.symbol === sym) return i.kind;
    return "";
  }

  function choose(id: number) {
    listId = id;
    localStorage.setItem(LIST_KEY, String(id));
    o.onList(id);
  }

  function feedTape() {
    if (!tape) return;
    clear(tapeSel, h("option", { value: "" }, "TAPE OFF"), ...lists.map((l) => h("option", { value: String(l.id), selected: l.id === tape.selection() }, `TAPE ${l.name}`)));
    const mine = new Set<string>((current()?.items ?? []).map((i: any) => i.symbol));
    tape.feed(feeder, { lists, quotes: Object.fromEntries(Object.entries(quotes).filter(([k]) => mine.has(k))), phase });
  }

  /** A row that is one button all over: its "⋯" stands beside it. */
  const withMore = (row: HTMLElement, sym: string, last?: number | null) => stockAt(h("div", { class: "wl-with-more" }, row, rowMore(sym)), sym, last);

  function drawScannerTab() {
    if (scanErr) return clear(wlBody, note(scanErr, "bad"));
    if (!scanRows.length) return clear(wlBody, h("p", { class: "dim small" }, "No active scanner movers yet."), h("a", { class: "mini", href: "/scanner", "data-nav": "1" }, "Open HOD Scanner ↗"));
    const shown = o.symbol();
    clear(
      wlBody,
      h(
        "div",
        { class: "wl-list wl-scan-list" },
        ...scanRows.slice(0, 35).map((r: any) => {
          const sym = String(r.symbol ?? "");
          const chg = typeof r.change_pct === "number" ? r.change_pct : null;
          const rvol = typeof r.relvol === "number" ? r.relvol : null;
          const vol = typeof r.volume === "number" ? r.volume : null;
          const pxv = typeof r.price === "number" ? r.price : null;
          const cls = chg !== null ? (chg >= 0 ? "up" : "down") : "";
          const tip = [vol !== null ? `Vol ${volumeWords(vol)}` : "", rvol !== null ? `RVOL ${rvol.toFixed(1)}x` : ""].filter(Boolean).join(" · ");
          const row = h(
            "button",
            {
              type: "button",
              class: `wl-scan-row${sym === shown ? " on" : ""}`,
              title: tip || undefined,
              onclick: () => o.pick(sym),
            },
            h("strong", { class: "sym" }, sym, haltChip(sym)),
            h("span", { class: "r" }, pxv !== null ? pxv.toFixed(pxv < 1 ? 4 : 2) : "—"),
            h("span", { class: `r ${cls}` }, chg !== null ? `${chg >= 0 ? "+" : ""}${chg.toFixed(1)}%` : "—"),
            h("span", { class: `r small ${rvol !== null ? `cv-rvol-${relVolTier(rvol)}` : "dim"}` }, rvol !== null ? `${rvol.toFixed(1)}x` : ""),
          );
          return withMore(row, sym, pxv);
        }),
      ),
      h("div", { class: "wl-foot small" }, h("a", { href: "/scanner", "data-nav": "1" }, "Full HOD Scanner ↗")),
    );
  }

  function drawPositionsTab() {
    const matched = (accts ?? []).filter((a) => a.broker.toLowerCase() === activeBroker);
    const pos = matched.flatMap((a) => (a.positions ?? []).map((p: any) => ({ ...p, acct: a.label })));
    if (!pos.length) {
      return clear(wlBody, h("p", { class: "dim small" }, `No open ${activeBroker.toUpperCase()} positions.`));
    }
    const shown = o.symbol();
    clear(
      wlBody,
      h(
        "div",
        { class: "wl-list wl-pos-list" },
        ...pos.map((p: any) => {
          const sym = String(p.symbol ?? "");
          const qty = p.qty ?? "—";
          const pl = p.pl;
          const cls = typeof pl === "number" ? (pl >= 0 ? "up" : "down") : "";
          const row = h(
            "button",
            {
              type: "button",
              class: `wl-scan-row${sym === shown ? " on" : ""}`,
              onclick: () => o.pick(sym),
            },
            h("strong", { class: "sym" }, sym, haltChip(sym)),
            h("span", { class: "r dim" }, `${qty}`),
            h("span", { class: "r" }, price(p.price)),
            h("span", { class: `r ${cls}` }, money(pl)),
          );
          return withMore(row, sym);
        }),
      ),
    );
  }

  function drawList() {
    clear(listSel, ...inOrder(lists).map((l) => h("option", { value: String(l.id), selected: l.id === current()?.id }, l.name)));
    feedTape();
    if (subMode === "scanner") return drawScannerTab();
    if (subMode === "positions") return drawPositionsTab();
    const l = current();
    if (!l) return clear(wlBody, h("p", { class: "dim" }, "No watchlists. Make one with NEW LIST."));
    if (!l.items.length) return clear(wlBody, h("p", { class: "dim" }, "Nothing on this list yet."));
    const shown = o.symbol();
    clear(
      wlBody,
      h(
        "div",
        { class: "wl-list", role: "list", "aria-label": l.name },
        ...l.items.map((i: any) => {
          const q = quotes[i.symbol];
          return watchRow(i, q, {
            phase,
            on: i.symbol === shown,
            ibkrFallback: viaSchwab && !!q && q.source !== "schwab",
            pick: () => o.pick(i.symbol),
            remove: () => removeItem(l.id, i.symbol),
            listName: l.name,
            listId: l.id,
          });
        }),
      ),
      o.find ? null : h("p", { class: "dim small" }, help),
    );
  }

  async function loadScanner() {
    const r = await get("/api/scanner");
    if (errorOf(r)) {
      scanErr = errorOf(r);
      if (subMode === "scanner") drawList();
      return;
    }
    scanErr = null;
    scanRows = Array.isArray(r.data?.rows) ? r.data.rows : [];
    if (subMode === "scanner") drawList();
  }

  async function loadLists() {
    const r = await get("/api/watchlists");
    const err = errorOf(r);
    if (err) return clear(wlBody, note(err, "bad"));
    lists = r.data.lists ?? [];
    if (!lists.find((l) => l.id === listId)) listId = lists[0]?.id ?? 0;
    if (listId) o.onList(listId);
    drawList();
    loadQuotes();
  }

  /** An Alpaca or Webull row, as the list shows one. */
  function snapshotRow(q: any, from: PriceFrom): any {
    const both = typeof q.last === "number" && typeof q.close === "number";
    return {
      shown: q.last,
      last: q.last,
      price: q.last,
      close: q.close,
      prev_close: q.close,
      change_pct: typeof q.change_ratio === "number" ? q.change_ratio * 100 : undefined,
      change: both ? q.last - q.close : undefined,
      bid: q.bid,
      ask: q.ask,
      volume: q.volume,
      source: from,
      src: q.src ?? `${FROM_NAME[from]} snapshot`,
      trade_ms: dataTime(q),
    };
  }

  /** One source's prices by symbol, or null; and what is odd about them. */
  async function readFrom(from: PriceFrom, syms: string[]): Promise<{ quotes: Record<string, any> | null; odd: [string, string] | null; now?: number }> {
    const most = from === "webull" ? 20 : 50;
    const r = await get(`/api/${from}/quotes?symbols=${encodeURIComponent(syms.slice(0, most).join(","))}`);
    const why = errorOf(r) ?? (r.data?.problem ? String(r.data.problem) : null);
    const got = errorOf(r) ? null : r.data?.quotes;
    const rows: [string, any][] = Array.isArray(got)
      ? got.map((q) => [String(q?.symbol ?? "").toUpperCase(), snapshotRow(q, from)])
      : got && typeof got === "object" ? Object.entries(got) : [];
    const unknown = Array.isArray(r.data?.odd) ? (r.data.odd as string[]) : [];
    const odd: [string, string] | null = why
      ? ["not read", `${FROM_NAME[from]}'s prices could not be read: ${why}`]
      : unknown.length ? [`${unknown.length} unknown`, `${FROM_NAME[from]} does not know ${unknown.join(", ")}.`]
      : syms.length > most ? [`first ${most}`, `${FROM_NAME[from]} is asked for the first ${most} of these ${syms.length} symbols.`] : null;
    return { quotes: rows.some(([sym, q]) => sym && typeof q?.shown === "number") ? Object.fromEntries(rows) : null, odd, now: r.serverNow };
  }

  /** Keeps the prices with how old they were when they came. */
  function take(got: Record<string, any>, now = Date.now()) {
    const since = (ms: number | null) => (ms && Number.isFinite(ms) ? Math.max(0, now - ms) : 0);
    for (const q of Object.values(got)) {
      // Of Schwab's rows the program says itself which are old; IBKR's have no time, only when they were read.
      const own = q.source === "schwab";
      const at = own ? null : dataTime(q);
      Object.assign(q, { heard: Date.now() - (own ? 0 : since(Date.parse(q.read_at))), age_s: at && since(at) / 1000, stale: own && q.stale === true });
    }
    quotes = { ...quotes, ...got };
  }

  function sayOdd(odd: [string, string] | null, notice?: [key: string, words: string]) {
    srcOdd = odd;
    if ((srcMark.textContent ?? "") !== (odd?.[0] ?? "")) clear(srcMark, odd ? num(odd[0], odd[1], "warn is-odd") : null);
    if (notice) remark(...notice, { still: () => el.isConnected && srcOdd?.[0] === odd?.[0] });
    drawList();
  }

  async function loadQuotes() {
    if (subMode === "scanner") {
      await loadScanner();
      return;
    }
    const l = current();
    const syms = (l?.items ?? []).filter((i: any) => i.kind !== "option" && i.kind !== "future").map((i: any) => i.symbol);
    if (!syms.length) return;
    const picked = srcSel.value as PriceFrom | "";
    const turns: PriceFrom[] = picked === "alpaca" ? ["alpaca", "webull", "moomoo"] : picked === "webull" ? ["webull", "moomoo"] : picked ? [picked] : [];
    const name = picked ? FROM_NAME[picked] : "Schwab";
    if (picked === "moomoo") o.onWatchSource?.("moomoo");
    let why: string | null = null;
    for (const from of turns) {
      const got = await readFrom(from, syms);
      if (srcSel.value !== picked) return;
      if (from === picked) why = got.odd?.[1] ?? null;
      if (!got.quotes) {
        if (picked === "moomoo") return sayOdd(got.odd ?? ["not read", "Moomoo sent no price."], got.odd ? ["watch.source", "Moomoo's prices for the list could not be read. They are asked for again by themselves."] : undefined);
        continue;
      }
      o.onWatchSource?.(from);
      take(got.quotes, got.now);
      if (from === picked) return sayOdd(got.odd);
      const other = `${name}'s prices for the list are not coming. It shows ${FROM_NAME[from]}'s meanwhile.`;
      return sayOdd([FROM_NAME[from], `${other} ${why ?? ""}`.trim()], ["watch.source", other]);
    }
    o.onWatchSource?.("schwab_ibkr");
    const r = await get(`/api/quotes?symbols=${encodeURIComponent(syms.join(","))}`);
    if (srcSel.value !== picked) return;
    const err = errorOf(r);
    if (err) return sayOdd(["not read", `The list's prices could not be read: ${err}`], ["watch.source", "The list's prices could not be read. They are asked for again by themselves."]);
    take(r.data.quotes ?? {}, r.serverNow);
    const via = r.data.schwab;
    viaSchwab = via?.source === "schwab";
    if (!picked && via?.source !== "ibkr") return sayOdd(null);
    const from = via?.source === "schwab" ? "Schwab" : "IBKR";
    const other = `${name}'s prices for the list are not coming. It shows ${from}'s meanwhile.`;
    sayOdd([from, `${other} ${(picked ? why : via?.problem) ?? ""}`.trim()], [picked ? "watch.source" : "watch.fallback", other]);
  }

  async function removeItem(id: number, sym: string) {
    const r = await post(`/api/watchlists/${id}/remove`, { symbol: sym });
    const err = errorOf(r);
    if (err) return clear(wlMsg, note(err, "bad"));
    clear(wlMsg, `${sym} taken off.`);
    loadLists();
  }

  listSel.addEventListener("change", () => {
    choose(Number(listSel.value));
    drawList();
    loadQuotes();
  });
  srcSel.addEventListener("change", () => {
    localStorage.setItem(WL_SRC_KEY, srcSel.value);
    quotes = {};
    viaSchwab = false;
    sayOdd(null);
    o.onWatchSource?.((srcSel.value as PriceFrom | "") || "schwab_ibkr");
    loadQuotes();
  });
  newBtn.addEventListener("click", async () => {
    const name = await askText("Name of the new watchlist (up to 40 characters):");
    if (!name) return;
    const r = await post("/api/watchlists", { name });
    const err = errorOf(r);
    if (err) return clear(wlMsg, note(err, "bad"));
    choose(r.data.id);
    loadLists();
  });
  delBtn.addEventListener("click", async () => {
    const l = current();
    if (!l || !(await askYes(`Delete the watchlist "${l.name}"? (It is kept in the store, marked deleted.)`))) return;
    const r = await post(`/api/watchlists/${l.id}/delete`, {});
    const err = errorOf(r);
    if (err) return clear(wlMsg, note(err, "bad"));
    loadLists();
  });
  addForm.addEventListener("submit", async (e) => {
    e.preventDefault();
    const l = current();
    const sym = addInput.value.trim().toUpperCase();
    if (!l || !sym) return;
    clear(wlMsg, `Adding ${sym}…`);
    const body: Record<string, string> = { symbol: sym };
    if (addKind.value) body.kind = addKind.value;
    const r = await post(`/api/watchlists/${l.id}/add`, body);
    const err = errorOf(r);
    if (err) return clear(wlMsg, note(err, "bad"));
    addInput.value = "";
    clear(wlMsg, `${sym} added.`);
    loadLists();
  });

  let started = false;
  let paused = false;
  let timer: ReturnType<typeof setInterval> | null = null;
  const startTimer = () => {
    if (timer !== null) return;
    timer = setInterval(() => {
      if (typeof document === "undefined" || (!el.isConnected && started)) {
        if (timer !== null) clearInterval(timer);
        timer = null;
        return;
      }
      if (!paused && !document.hidden) void loadQuotes();
    }, QUOTES_MS);
  };
  startTimer();
  const onClock = (e: Event) => {
    const p = (e as CustomEvent).detail?.phase;
    if (typeof p === "string" && p !== phase) {
      phase = p;
      drawList();
    }
  };
  window.addEventListener("station:clock", onClock);
  const offAccts = onAccounts((l) => {
    accts = l.filter((a) => !a.hidden);
    if (subMode === "positions") drawList();
  });
  const offBroker = onActiveBroker((b) => {
    activeBroker = b;
    if (subMode === "positions") drawList();
  });
  // A list changed by a button, the menu, another window or AskJ.
  const offPicks = onPicks(() => void loadLists());
  const ready = loadLists().then(() => {
    started = true;
  });
  return {
    el,
    ready,
    redraw: drawList,
    kindOf,
    listId: () => listId,
    setPhase: (p) => {
      phase = p;
      drawList();
    },
    stop: () => {
      if (timer !== null) clearInterval(timer);
      timer = null;
      if (typeof window !== "undefined") window.removeEventListener("station:clock", onClock);
      halts.dispose();
      offPicks();
      offAccts();
      offBroker();
      tape?.leave(feeder);
    },
    setPaused: (on: boolean) => {
      if (paused === on) return;
      paused = on;
      if (on) {
        if (timer !== null) clearInterval(timer);
        timer = null;
      } else if (el.isConnected) {
        startTimer();
        if (!document.hidden) void loadQuotes();
      }
    },
  };
}

export interface ChartPanel {
  el: HTMLElement;
  view: ChartView;
  show(sym: string): Promise<void>;
  symbol(): string;
  state(): ChartState;
  setDesk(d: any): void;
  boxOpen(): boolean;
  stop(): void;
  setPaused?(paused: boolean): void;
}

export async function chartPanel(o: {
  symbol: string;
  state: Partial<ChartState>;
  kindOf: (s: string) => string;
  onNews: (s: string) => void;
  onState: (symbol: string, s: ChartState) => void;
  onSourceChange?: () => void;
  onQuickSide?: (side: "BUY" | "SELL") => boolean;
  symbolBox?: (s: string) => void;
  ownPoll?: boolean;
  /** The day's figures in a line beside the symbol: a chart alone in its window. */
  dayLine?: boolean;
  mayOpen?: () => string | null;
  kept?: HTMLElement;
}): Promise<ChartPanel> {
  let symbol = o.symbol;
  void loadGlobalChartSettings();
  const [schwabSt, webullSt, moomooSt, alpacaSt] = await Promise.all([
    schwabStatus(),
    typeof webullStatus === "function" ? webullStatus() : Promise.resolve(undefined),
    typeof moomooStatus === "function" ? moomooStatus() : Promise.resolve(undefined),
    typeof alpacaStatus === "function" ? alpacaStatus() : Promise.resolve(undefined),
  ]);
  const dayLine = o.dayLine ? h("div", { class: "cv-day-line" }) : undefined;
  const chart = chartView({
    dayLine,
    schwab: schwabSt,
    webull: webullSt,
    moomoo: moomooSt,
    alpaca: alpacaSt,
    onSource: () => {
      tradeLinks();
      o.onSourceChange?.();
    },
    state: o.state,
    onState: (s) => o.onState(symbol, s),
  });
  const kept = () => chart.kept?.() ?? chart.state();
  const told = h("div", { class: "ob-toldhost", "aria-live": "polite" });
  const coBannerHost = h("div", { class: "co-banner-host", "aria-live": "polite" });
  const box = orderBox({ view: chart, symbol, ownPoll: o.ownPoll === true, told, kept: o.kept });
  const chartOrdersCtl = attachChartOrders({
    chart,
    getSymbol: () => symbol,
    isBusy: () => box.isOpen(),
    bannerHost: coBannerHost,
  });
  const chartTitle = h("span", { class: "sym" });
  const options = h("a", { class: "button mini", "data-nav": "1", href: "/options" }, "Option chain");
  const buy = h("a", { class: "button buy", "data-nav": "1", href: "/ticket" }, "▲ BUY");
  const sell = h("a", { class: "button sell", "data-nav": "1", href: "/ticket" }, "▼ SELL");
  const srcLine = h("p", { class: "small dim ws-src", "aria-live": "polite" });
  const chooserHost = h("div", {});
  const chartNews = h("button", { type: "button", class: "mini", onclick: () => o.onNews(symbol) }, "News");
  for (const [a, side] of [
    [buy, "BUY"],
    [sell, "SELL"],
  ] as const) {
    const refused = () => {
      const no = box.isOpen() ? null : (o.mayOpen?.() ?? null);
      if (no) clear(chooserHost, h("p", { class: "note warn ob-refused", role: "status" }, no));
      return no !== null;
    };
    const ask = async () => {
      if (refused()) return;
      const lv = await get("/api/live");
      clear(chooserHost, orderChooser(side, symbol, lv.data?.modes?.me?.mode, () => clear(chooserHost), () => !refused() && box.open(side)));
    };
    a.addEventListener("click", (e) => {
      o.onQuickSide?.(side);
      const onSchwab = chart.source() === "schwab";
      if (!onSchwab && (e.ctrlKey || e.metaKey || e.shiftKey || e.button > 0)) return;
      e.preventDefault();
      e.stopPropagation();
      if (!onSchwab) return refused() ? undefined : box.open(side);
      void ask();
    });
    a.addEventListener("auxclick", (e) => {
      if (chart.source() !== "schwab") return;
      e.preventDefault();
      e.stopPropagation();
      void ask();
    });
  }
  let symBox: HTMLElement | null = null;
  if (o.symbolBox) {
    const typed = o.symbolBox;
    const input = h("input", { name: "symbol", autocomplete: "off", autocapitalize: "characters", spellcheck: "false", maxlength: "12", placeholder: "SYMBOL", "aria-label": "Symbol for this chart" }) as HTMLInputElement;
    symBox = h("form", { class: "cv-sym" }, input);
    symBox.addEventListener("submit", (e) => {
      e.preventDefault();
      const s = symbolParam(input.value);
      if (!s) return;
      input.value = "";
      typed(s);
    });
  }
  chart.more?.beside.append(options, chartNews, h("span", { class: "cv-sides" }, buy, sell));
  const addBtn = addButton(symbol, "line", () => chart.lastPrice()?.price ?? null);
  const recBtn = recordDot(symbol);
  chart.menus.append(addBtn, recBtn, box.at);
  const el = wpanel(3, "CHART", "chart", [symBox, dayLine].filter((x) => !!x), chart.notes ? null : srcLine, chooserHost, coBannerHost, told, h("div", { class: "cv-trade" }, chart.el, box.el));
  chart.notes?.append(srcLine);
  el.querySelector("#wp-chart")?.append(chartTitle);
  let wasBoxOpen = box.isOpen();
  const boxObs = new MutationObserver(() => {
    const nowOpen = box.isOpen();
    if (wasBoxOpen && !nowOpen) chartOrdersCtl.rebind();
    wasBoxOpen = nowOpen;
  });
  boxObs.observe(el, { attributes: true, attributeFilter: ["class"] });

  function tradeLinks() {
    const onSchwab = chart.source() === "schwab";
    clear(chooserHost);
    for (const [a, side] of [
      [buy, "BUY"],
      [sell, "SELL"],
    ] as const) {
      a.setAttribute("href", ticketPath({ side, symbol }));
      a.setAttribute("aria-label", `${side === "BUY" ? "Buy" : "Sell"} ${symbol}: ${onSchwab ? "choose where the order goes" : "open the order box beside the chart"}`);
      a.textContent = `${side === "BUY" ? "▲" : "▼"} ${side}`;
      if (onSchwab) a.setAttribute("aria-haspopup", "dialog");
      else a.removeAttribute("aria-haspopup");
    }
    srcLine.textContent = chart.source() === "webull" || chart.source() === "moomoo" || chart.source() === "alpaca" ? "" : deskLine(onSchwab, orderAt());
  }

  async function show(sym: string) {
    symbol = sym;
    addAbout(addBtn, symbol);
    recordAbout(recBtn, symbol);
    stockAt(chart.el, symbol, () => chart.lastPrice()?.price ?? null);
    clear(chartTitle, ` · ${symbol}`);
    const k = o.kindOf(symbol);
    chartTitle.title = `${k ? k + ", " : ""}the chart`;
    options.setAttribute("href", `/options?symbol=${encodeURIComponent(symbol)}`);
    options.setAttribute("aria-label", `Option chain for ${symbol}`);
    tradeLinks();
    chartNews.textContent = `News of ${symbol}`;
    box.setSymbol(symbol);
    o.onState(symbol, kept());
    await chart.show(symbol);
    box.refresh();
    chartOrdersCtl.refresh();
  }

  return {
    el,
    view: chart,
    show,
    symbol: () => symbol,
    state: kept,
    setDesk: (d) => {
      box.setDesk(d);
      chart.setPassiveDesk?.(d);
    },
    boxOpen: () => box.isOpen(),
    stop: () => {
      boxObs.disconnect();
      chartOrdersCtl.stop();
      box.stop();
      if (o.kept) o.kept.prepend(...Array.from(told.children));
      chart.dispose();
    },
    setPaused: (on: boolean) => chart.setPaused?.(on),
  };
}

export function newsPanel(o: { filter: string | null; symbol: string | null; onState: (s: { filter: string; symbol: string | null }) => void }) {
  const strip = h("span", { class: "strip-extra" });
  const news = newsView({ strip, limit: 60, filter: o.filter, symbol: o.symbol, onState: o.onState });
  return { el: wpanel(5, "NEWS", "news", [strip], news.el), news };
}

export function askjPanel() {
  const claude = claudeView();
  return { el: wpanel(6, "ASKJ", "claude", [claude.strip], claude.el), claude };
}

export function chartHref(symbol: string, s: ChartState): string {
  return withParams("/w/chart", "", { symbol, ...chartParams(s) });
}

const LAYOUT_CHART = { ...START_VIEW, type: "candles", inds: ["volume"] };

interface Live {
  area: Area;
  el: HTMLElement;
  n: number;
  ready: Promise<unknown>;
  stop(): void;
  setDesk?(d: any): void;
  follow?(s: string, linked?: boolean): void;
  state(): Record<string, unknown>;
  chart?: ChartPanel;
  watch?: WatchPanel;
  news?: ReturnType<typeof newsPanel>;
  askj?: ReturnType<typeof askjPanel>;
  level2?: ReturnType<typeof level2Panel>;
  quicktrade?: ReturnType<typeof quickTradePanel>;
  botcmd?: ReturnType<typeof botCmdPanel>;
  orderentry?: ReturnType<typeof orderEntryPanel>;
  quotes?: ReturnType<typeof quotesPanel>;
  menuSq?: HTMLElement;
  linkChip?: LinkChip;
  maxBtn?: HTMLButtonElement;
  tabsEl?: HTMLElement;
  paused?: boolean;
  pausedBroker?: string;
  maxHidden?: boolean;
  setMaxPaused?: (paused: boolean) => void;
}

REGISTRY.watchlist.make = watchPanel;
REGISTRY.books.make = booksPanel;
REGISTRY.chart.make = chartPanel;
REGISTRY.orders.make = ordersPanel;
REGISTRY.news.make = newsPanel;
REGISTRY.askj.make = askjPanel;
REGISTRY.level2.make = level2Panel;
REGISTRY.trade.make = quickTradePanel;
REGISTRY.bots.make = botCmdPanel;
REGISTRY.orderentry.make = orderEntryPanel;
REGISTRY.quotes.make = quotesPanel;

// Kept in memory only so a duplicated or reloaded tab never shares an id.
const PAGE_WORKSPACE_ID = randomDockId();

export async function workspace(root: HTMLElement, opts?: { workspaceId?: string }) {
  const workspaceId = opts?.workspaceId ?? PAGE_WORKSPACE_ID;
  root.dataset.workspaceId = workspaceId;
  const seenDockIds = new Map<string, number>();
  const committedDockOps = new Map<string, number>();
  const inFlightDockOps = new Map<string, Promise<void>>();
  function rememberCommittedDockOp(opId: string, committedAt: number) {
    if (committedDockOps.has(opId)) committedDockOps.delete(opId);
    committedDockOps.set(opId, committedAt);
    while (committedDockOps.size > DOCK_COMMITTED_CAP) {
      const oldest = committedDockOps.keys().next().value;
      if (oldest === undefined) break;
      committedDockOps.delete(oldest);
    }
  }
  const q = params();
  let symbol = symbolParam(q.get("symbol")) ?? symbolParam(localStorage.getItem(SYMBOL_KEY)) ?? "GLDM";
  const write = (c: Record<string, string | null>) => root.isConnected && setParams(c);
  if (stockWindow() && q.get("link")) symbol = lastLinkSymbol(q.get("link")!) ?? symbol;
  const link = linkControl({ initial: linkParam(q.get("link"), "none"), onSymbol: (s) => pick(s, false), onChange: (l) => write({ link: l === "none" ? null : l }) });

  const cached = cachedLayouts();
  let saved: Saved[] = cached.saved;
  let marks: Marks | null = cached.marks;
  let listOk = false;
  let name = HOME;
  // The open layout is one of the saved ones, whatever its name.
  let own = false;
  /** The layout as it was made; `base` is that with the sizes dragged here, and `doc` what stands on the page. */
  let design: LayoutDoc = BUILT_INS[HOME];
  const sizesOf = () => `${own ? "own " : ""}${name.toLowerCase()}`;
  let base: LayoutDoc = withSizes(sizesOf(), design);
  let doc: LayoutDoc = copyDoc(base);
  // Day trade and a stock's own window: each box has its own place and size, kept in this browser as parts of the window.
  let boxShares: Boxes | null = null;
  let boxNow: Boxes = {};
  let boxesApart = false;
  /** Each takes one move of the boxes back. */
  let undos: (() => void)[] = [];
  const boxed = () => !own && BOXED.includes(name);
  const stockKey = `${STOCK} ${linkParam(q.get("link"), "none") !== "none" ? linkParam(q.get("link"), "none") : `w${(q.get("set") ?? "").slice(0, 3)}`}`;
  const keptName = () => (name === STOCK ? stockKey : name);
  /** The boxes of one stock: those with its color. */
  const setOf = (id: string): string[] => {
    const lk = doc.areas.find((a) => a.id === id)?.link;
    return !lk || lk === "desk" || lk === "none" ? [id] : doc.areas.filter((a) => a.link === lk).map((a) => a.id);
  };
  /** A stock's own window has the one stock: there each box is moved, and pushed, alone. */
  const together = (id: string) => (boxesApart || name === STOCK ? [id] : setOf(id));
  /** Less the edge to pull by, right and under the last box. */
  const roomNow = () => {
    const r = grid.getBoundingClientRect();
    return { w: Math.max(320, Math.floor(r.width) - 8), h: Math.max(240, Math.floor(r.height) - 8) };
  };
  const placed = (): Boxes => (boxShares ? fromShares(boxShares, doc, roomNow()) : seed(doc, roomNow(), name === STOCK ? () => doc.areas.map((a) => a.id) : setOf));
  function takeKept() {
    boxShares = null;
    boxesApart = false;
    undos = [];
    if (!boxed()) return;
    const charts = params().get("charts");
    const k = readKept(keptName()) ?? (name === STOCK && !charts ? readKept(STOCK) : null);
    design = k?.doc ?? withCharts(BUILT_INS[name], name === STOCK ? charts : null);
    boxShares = k?.boxes ?? null;
    boxesApart = k?.apart === true;
    base = copyDoc(design);
    doc = copyDoc(design);
  }
  /** Kept as it stands, with no Save; a new stock window starts like the one a person arranged last. */
  function keepBoxed(arranged = false) {
    if (!boxed() || !lives.length) return;
    const now = { doc: snapshot(), boxes: boxShares, ...(boxesApart ? { apart: true } : {}) };
    // The candles picked, also while others stand in for them.
    for (const a of now.doc.areas) {
      const was = doc.areas.find((x) => x.id === a.id);
      if (a.panel === "chart" && was && activeTabOf(was).state.size) activeTabOf(a).state = a.state = { ...a.state, range: activeTabOf(was).state.range, size: activeTabOf(was).state.size };
    }
    writeKept(keptName(), now);
    if (name === STOCK && arranged) writeKept(STOCK, now);
    design = copyDoc(doc);
    base = copyDoc(doc);
    forceDirty = false;
  }
  let waitingFor: string | null = null;
  // The list of saved layouts was read since this page opened.
  let listed = false;
  let lives: Live[] = [];
  let pollRef: DeskPoll | null = null;
  let lastDesk: any = null;
  let serverBudget: ServerBudget | null = null;
  let schwabSignedInNow = false;
  let schwabStNow: SchwabStatus | undefined;
  let webullStNow: WebullStatus | null = null;
  let moomooStNow: WebullStatus | null = null;
  let alpacaStNow: AlpacaStatus | null = null;
  let watchSrcRuntime: "alpaca" | "webull" | "moomoo" | "schwab_ibkr" | null = null;
  let activeAreaId = "a1";
  let maximizedAreaId: string | null = null;
  let forceDirty = false;
  let suppressTabClick = false;
  let cancelDragNow: (() => void) | null = null;
  let catHandle: { close: () => void; el: HTMLElement } | null = null;
  let grid = h("div", { class: "ws-grid" });
  const sheet = h("style", {});
  const kept = h("div", { class: "ws-kept", "aria-live": "polite" });
  const said = h("span", { class: "ws-lsay", role: "status", "aria-live": "polite" });
  const extrasEl = h("span", { class: "ws-extras" });
  let gridSync = true;
  const gridBtn = h(
    "button",
    { type: "button", class: "mini ws-grid-btn", "aria-expanded": "false", "aria-haspopup": "menu", title: "Multi-chart grid presets (1 to 16 charts)" },
    "GRID ▾",
  ) as HTMLButtonElement;
  const gridPop = h("div", { class: "ws-grid-pop", role: "menu", hidden: true });
  const gridWrap = h("span", { class: "ws-grid-wrap" }, gridBtn, gridPop);
  const syncBtn = h(
    "button",
    {
      type: "button",
      class: "mini ws-sync-btn",
      "aria-pressed": "true",
      title: "Sync symbol link across chart grid",
      onclick: () => void toggleGridSync(),
    },
    "Sync",
  ) as HTMLButtonElement;
  const lockBtn = h("button", { type: "button", class: "mini ws-lock-btn", "aria-pressed": "false", onclick: () => toggleLock() }) as HTMLButtonElement;
  const budgetPill = h("span", { class: "ws-budget" });
  const budgetHelp = hint("", "the data budget");
  const budgetWrap = h("span", { class: "ws-budget-wrap" }, budgetPill, budgetHelp);
  extrasEl.append(gridWrap, syncBtn, lockBtn, budgetWrap);
  const control = h("div", { class: "ws-layout" });

  const canonSettings = (v: unknown): unknown => {
    if (Array.isArray(v)) return v.map(canonSettings);
    if (v && typeof v === "object") {
      const out: Record<string, unknown> = {};
      for (const k of Object.keys(v as Record<string, unknown>).sort()) {
        out[k] = canonSettings((v as Record<string, unknown>)[k]);
      }
      return out;
    }
    return v;
  };
  const settingsSig = (d: LayoutDoc): string =>
    JSON.stringify(
      d.areas.map((a) => {
        reconcileArea(a);
        return a.tabs.map((t) =>
          t.panel === "chart" && t.state?.settings && !isEmptyPartialSettings(t.state.settings as PartialChartSettings)
            ? canonSettings(t.state.settings)
            : null,
        );
      }),
    );
  /** MAIN and DESK keep their symbol, size and list in the address's plain words, so an old link still opens as it did. */
  const plainNamed = () => !own && (name === HOME || name === "DESK");
  /** The built-in calm screens: a panel's head is its name, and its tools are behind one "⋯". */
  const calm = () => !own && (name === HOME || name === "READ");
  const lockKey = () => `ws.${name.toLowerCase()}.locked`;
  // Another size is no other layout.
  const unsized = (d: LayoutDoc): LayoutDoc => ({ ...d, cols: [], rows: [] });
  const sameSizes = (a: LayoutDoc, b: LayoutDoc) => a.cols.join() === b.cols.join() && a.rows.join() === b.rows.join();
  const plainDesk = () => plainNamed() && !forceDirty && structureOf(unsized(doc)) === structureOf(unsized(BUILT_INS[name]));
  const plainDeskLayout = () => plainNamed() && !forceDirty && structureOfNoLock(unsized(doc)) === structureOfNoLock(unsized(BUILT_INS[name]));
  /** A changed MAIN or DESK: each panel keeps its own words from here on. */
  const leavePlain = () => plainNamed() && write({ layout: name, range: null, size: null, type: null, ind: null, ext: null, src: null, list: null, filter: null, nsym: null });
  const dirty = () => forceDirty || structureOf(doc) !== structureOf(base) || settingsSig(doc) !== settingsSig(base);
  const charts = () => lives.filter((l) => l.area.panel === "chart");
  const openBox = () => lives.find((l) => l.chart?.boxOpen()) ?? null;
  const isLocked = () => Boolean(doc.locked) || openBox() !== null;
  const desktopOk = () => (fitWindow() && window.innerWidth >= FIT_FROM) || !(typeof window !== "undefined" && ((typeof window.matchMedia === "function" && window.matchMedia("(max-width: 1099px)").matches) || (window.innerWidth > 0 && window.innerWidth < 768)));
  const say = (...parts: (Node | string)[]) => clear(said, ...parts);
  let later: (() => Promise<void>) | null = null;
  function wait(fn: () => Promise<void>) {
    later = fn;
    say(REBUILD_WAITS);
  }
  function boxClosed() {
    if (!later || openBox()) return;
    const f = later;
    later = null;
    say("");
    void f();
  }

  const legacy = (a: Area) => plainNamed() && a.tabs.length === 1 && BUILT_INS[name].areas.some((d) => d.id === a.id && d.panel === a.panel);
  function writeState(a: Area, st: Record<string, unknown>) {
    reconcileArea(a);
    const tab = activeTabOf(a);
    const hasSettingsKey = Object.prototype.hasOwnProperty.call(st, "settings");
    const keepSettings = !hasSettingsKey && tab.panel === "chart" && tab.state.settings ? { settings: tab.state.settings } : {};
    tab.state = cleanState(tab.panel, { ...keepSettings, ...st });
    a.state = tab.state;
    if (legacy(a)) {
      if (a.panel === "watchlist") write({ list: String(st.list ?? "") });
      if (a.panel === "news") write({ filter: (st.filter as string) ?? null, nsym: (st.symbol as string) ?? null });
      paintBudget();
      return;
    }
    if (boxed()) keepBoxed();
    else write({ [a.id]: encodeArea(a, tab.state) });
    paintBudget();
  }
  function startState(a: Area, fromUrl = true): Record<string, unknown> {
    reconcileArea(a);
    if (legacy(a)) {
      if (!fromUrl) return { ...activeTabOf(a).state };
      if (a.panel === "chart") return chartStateOf(q0());
      if (a.panel === "watchlist") {
        const n = Number(q0().get("list") ?? NaN);
        return Number.isInteger(n) && n > 0 ? { list: n } : {};
      }
      if (a.panel === "news") return { filter: q0().get("filter"), symbol: symbolParam(q0().get("nsym")) };
      return {};
    }
    if (!fromUrl || boxed()) return { ...activeTabOf(a).state };
    const raw = q0().get(a.id);
    const decoded = decodeArea(a, raw);
    if (raw !== null && decoded.active !== a.active) {
      a.active = decoded.active;
      reconcileArea(a);
    }
    const tab = activeTabOf(a);
    return { ...tab.state, ...decoded.state };
  }
  const q0 = () => params();

  function panelSymLock(l: Live): string | null {
    reconcileArea(l.area);
    const raw = activeTabOf(l.area).state?.symLock;
    return typeof raw === "string" ? symbolParam(raw) : null;
  }

  function panelCurrentSym(l: Live): string {
    if (l.chart) return l.chart.symbol() || symbol;
    if (l.level2) return l.level2.symbol() || symbol;
    if (l.quicktrade) return l.quicktrade.currentSymbol() || symbol;
    if (l.news) return l.news.news.state().symbol || symbol;
    return symbol;
  }

  function setPanelSymLock(l: Live, sym: string | null) {
    reconcileArea(l.area);
    const tab = activeTabOf(l.area);
    const clean = sym ? symbolParam(sym) : null;
    if (clean) tab.state.symLock = clean;
    else delete tab.state.symLock;
    l.area.state = tab.state;
    if (!legacy(l.area)) writeState(l.area, tab.state);
    if (clean) l.follow?.(clean, false);
    paintSq(l);
    paintTabs(l);
    paintControl();
  }

  function deliver(n: string, s: string, from: Live | null, toDesk: boolean) {
    for (const l of lives) if (l !== from && l.area.link === n && !panelSymLock(l)) l.follow?.(s, true);
    if (toDesk && link.link() === n) pick(s, false);
  }
  function fromPanel(src: Live, s: string) {
    const n = src.area.link;
    if (n === "desk") return pick(s, true, src);
    if (n === "none") return;
    rememberLinkSymbol(n, s);
    bus("jz.link").post({ from: WINDOW_ID, link: n, symbol: s });
    deliver(n, s, src, true);
    toOrderWindow(n, s);
  }
  /** With several tickets open, the pad's Buy and Sell keys follow the stock pressed: its ticket, or none where a chart or a book has none. */
  function aimFrom(l: Live) {
    const tickets = lives.filter((x) => x.quicktrade);
    if (tickets.length < 2) return;
    if (l.quicktrade) return aimPad(l.el);
    const same = tickets.filter((x) => x.area.link === l.area.link && x.area.link !== "none");
    if (!l.chart && !l.level2) return void (same[0] && aimPad(same[0].el));
    const s = panelCurrentSym(l);
    const at = same.find((x) => x.quicktrade!.currentSymbol() === s) ?? tickets.find((x) => x.quicktrade!.currentSymbol() === s);
    aimPad(at ? at.el : "none");
  }
  /** The stock of Day trade pressed last: a symbol picked outside the boxes goes there. */
  let lastSet: string = DAY_LINKS[0];
  function pressed(e: Event) {
    const linked = lives.filter((l) => l.area.link !== "desk" && l.area.link !== "none");
    const at = linked.find((l) => l.el.contains(e.target as Node)) ?? (stockWindow() ? linked[0] : undefined);
    if (!at) return void (stockWindow() && toOrderWindow(link.link(), symbol));
    const n = at.area.link;
    if (DAY_LINKS.some((l) => l === n)) lastSet = n;
    toOrderWindow(n, lastLinkSymbol(n) ?? symbolParam(String((at.state?.() as any)?.symbol ?? "")));
  }
  if (stockWindow() || dayDesk()) root.addEventListener("pointerdown", pressed, true);
  function toSet(n: string, s: string) {
    rememberLinkSymbol(n, s);
    bus("jz.link").post({ from: WINDOW_ID, link: n, symbol: s });
    deliver(n, s, null, true);
    toOrderWindow(n, s);
  }
  const offBus = bus("jz.link").on((m) => {
    if (!m || m.from === WINDOW_ID || typeof m.link !== "string") return;
    const s = symbolParam(typeof m.symbol === "string" ? m.symbol : null);
    if (s) {
      rememberLinkSymbol(m.link, s);
      deliver(m.link, s, null, false);
    }
  });

  function pick(s: string, mine: boolean, from: Live | null = null) {
    symbol = s;
    window.dispatchEvent(new CustomEvent("station:shown", { detail: s }));
    for (const l of lives) if (l !== from && l.area.link === "desk" && !panelSymLock(l)) l.follow?.(s, !mine);
    if (!plainDesk()) {
      localStorage.setItem(SYMBOL_KEY, s);
      write({ symbol: s });
    }
    if (mine) {
      link.share(s);
      const n = link.link();
      if (n !== "none") for (const l of lives) if (l !== from && l.area.link === n && !panelSymLock(l)) l.follow?.(s, false);
    }
  }

  async function make(a: Area, n: number, fresh = false, fromUrl = true): Promise<Live> {
    const st = startState(a, fromUrl);
    const live = { area: a, n } as Live;
    const symLockInit = symbolParam(typeof st.symLock === "string" ? st.symLock : null);
    const linkedFallback = a.link !== "desk" && a.link !== "none" ? lastLinkSymbol(a.link) : null;
    if (a.panel === "watchlist") {
      let shown = "";
      const w = watchPanel({
        list: (st.list as number) ?? null,
        symbol: () => (live.area.link === "desk" ? symbol : shown),
        pick: (s) => {
          if (live.area.link === "desk") return pick(s, true);
          shown = s;
          w.redraw();
          fromPanel(live, s);
        },
        onList: (id) => writeState(live.area, { list: id }),
        onWatchSource: (src) => {
          watchSrcRuntime = src;
          paintBudget();
        },
      });
      Object.assign(live, {
        el: w.el,
        watch: w,
        ready: w.ready,
        stop: w.stop,
        setMaxPaused: (on: boolean) => w.setPaused?.(on),
        follow: (s: string) => {
          if (live.area.link !== "desk") shown = s;
          w.redraw();
        },
        state: () => (w.listId() ? { list: w.listId() } : {}),
      });
    } else if (a.panel === "books") {
      const b = booksPanel();
      let heldDesk: any = null;
      Object.assign(live, {
        el: b.el,
        ready: Promise.resolve(),
        stop: () => {},
        setDesk: (d: any) => {
          if (live.maxHidden) heldDesk = d;
          else b.set(d);
        },
        setMaxPaused: (on: boolean) => {
          if (!on && heldDesk) {
            const d = heldDesk;
            heldDesk = null;
            b.set(d);
          }
        },
        state: () => ({}),
      });
    } else if (a.panel === "orders") {
      const o = ordersPanel((s) => (live.area.link === "desk" ? pick(s, true) : fromPanel(live, s)));
      let heldDesk: any = null;
      Object.assign(live, {
        el: o.el,
        ready: Promise.resolve(),
        stop: () => o.stop?.(),
        setDesk: (d: any) => {
          if (live.maxHidden) heldDesk = d;
          else o.set(d);
        },
        setMaxPaused: (on: boolean) => {
          if (!on && heldDesk) {
            const d = heldDesk;
            heldDesk = null;
            o.set(d);
          }
        },
        state: () => ({}),
      });
    } else if (a.panel === "news") {
      let pendingNewsSym: string | null | undefined;
      const initSym = symLockInit ?? (st.symbol as string) ?? (a.link === "desk" && !st.filter ? symbol : linkedFallback);
      const nw = newsPanel({
        filter: (st.filter as string) ?? null,
        symbol: initSym,
        onState: (x) => {
          const keepLock = panelSymLock(live);
          writeState(live.area, { filter: x.filter, symbol: x.symbol, ...(keepLock ? { symLock: keepLock } : {}) });
          paintSq(live);
          paintTabs(live);
        },
      });
      Object.assign(live, {
        el: nw.el,
        news: nw,
        ready: nw.news.refresh(),
        stop: () => nw.news.stop(),
        setMaxPaused: (on: boolean) => {
          if (on) {
            nw.news.setPaused(true);
            return;
          }
          if (pendingNewsSym !== undefined) {
            const nextSym = pendingNewsSym;
            pendingNewsSym = undefined;
            nw.news.setSymbol(nextSym);
          }
          nw.news.setPaused(false);
        },
        follow: (s: string) => {
          if (live.maxHidden) {
            pendingNewsSym = s;
            activeTabOf(live.area).state.symbol = s;
            live.area.state = activeTabOf(live.area).state;
            return;
          }
          nw.news.setSymbol(s);
        },
        state: () => ({ ...nw.news.state(), ...(pendingNewsSym !== undefined ? { symbol: pendingNewsSym } : {}) }),
      });
    } else if (a.panel === "askj") {
      const k = askjPanel();
      Object.assign(live, { el: k.el, askj: k, ready: k.claude.refresh(), stop: () => {}, state: () => ({}) });
    } else if (a.panel === "level2") {
      let shown = symLockInit ?? (a.link === "desk" ? symbol : ((st.symbol as string) ?? linkedFallback ?? symbol));
      const host = h("div", { class: "ws-fill" });
      const l2 = level2Panel({
        symbol: () => (live.area.link === "desk" && !panelSymLock(live) ? symbol : shown),
        initialTab: (st.tab as Level2Tab) ?? "both",
        bare: calm(),
        onState: (s) => {
          const keepLock = panelSymLock(live);
          writeState(live.area, { ...s, ...(keepLock ? { symLock: keepLock } : {}) });
        },
      });
      host.append(l2.el);
      Object.assign(live, {
        el: l2.el,
        level2: l2,
        ready: l2.ready,
        stop: () => l2.stop(),
        setMaxPaused: (on: boolean) => l2.setPaused?.(on),
        follow: (s: string) => {
          if (live.area.link !== "desk" || panelSymLock(live)) shown = s;
          l2.show(s);
          paintSq(live);
        },
        state: () => {
          const keepLock = panelSymLock(live);
          return { ...l2.state(), ...(keepLock ? { symLock: keepLock } : {}) };
        },
      });
    } else if (a.panel === "trade") {
      const sym = symLockInit ?? (a.link === "desk" ? symbol : ((st.symbol as string) ?? linkedFallback ?? symbol));
      const bodyHost = h("div", { class: "ws-trade-host" });
      const el = wpanel(8, "TRADE", "trade", [], bodyHost);
      const qt = quickTradePanel(bodyHost, {
        symbol: sym,
        own: !boxed() ? undefined : a.link !== "desk" ? a.link : link.link() !== "none" ? link.link() : `w${(q.get("set") ?? "").slice(0, 3)}`,
        onSymbol: (s) => {
          const tab = activeTabOf(live.area);
          tab.state.symbol = s;
          live.area.state = tab.state;
          paintSq(live);
          paintTabs(live);
          if (!panelSymLock(live)) fromPanel(live, s);
        },
      });
      Object.assign(live, {
        el,
        quicktrade: qt,
        ready: Promise.resolve(),
        stop: () => qt.stop(),
        follow: (s: string) => {
          if (live.area.link === ORDER_LINK || boxed() || stockWindow()) qt.showFresh(s);
          else qt.show(s);
          paintSq(live);
        },
        state: () => {
          const keepLock = panelSymLock(live);
          return {
            ...(keepLock ? { symLock: keepLock } : {}),
            ...(live.area.link !== "desk" ? { symbol: qt.currentSymbol() } : {}),
          };
        },
      });
    } else if (a.panel === "bots") {
      const bodyHost = h("div", { class: "ws-bots-host" });
      const el = wpanel(9, "BOT COMMAND", "bots", [], bodyHost);
      let curMode: BotCmdMode = st.mode === "research" ? "research" : "live";
      const bc = botCmdPanel(bodyHost, {
        initialMode: curMode,
        onMode: (m) => {
          curMode = m;
          writeState(live.area, { mode: m });
        },
      });
      Object.assign(live, {
        el,
        botcmd: bc,
        ready: Promise.resolve(),
        stop: () => bc.stop(),
        state: () => ({ mode: curMode }),
      });
    } else if (a.panel === "orderentry") {
      const sym = symLockInit ?? (a.link === "desk" ? symbol : ((st.symbol as string) ?? linkedFallback ?? symbol));
      const oe = orderEntryPanel({
        symbol: sym,
        onSymbol: (s) => {
          const tab = activeTabOf(live.area);
          tab.state.symbol = s;
          live.area.state = tab.state;
          paintSq(live);
          paintTabs(live);
          if (!panelSymLock(live)) fromPanel(live, s);
        },
      });
      Object.assign(live, {
        el: oe.el,
        orderentry: oe,
        ready: Promise.resolve(),
        stop: () => oe.stop(),
        follow: (s: string) => {
          oe.show(s);
          paintSq(live);
        },
        state: () => {
          const keepLock = panelSymLock(live);
          return {
            ...(keepLock ? { symLock: keepLock } : {}),
            ...(live.area.link !== "desk" ? { symbol: oe.currentSymbol() } : {}),
          };
        },
      });
    } else if (a.panel === "quotes") {
      const sym = symLockInit ?? (a.link === "desk" ? symbol : ((st.symbol as string) ?? linkedFallback ?? symbol));
      const qp = quotesPanel({ symbol: sym });
      Object.assign(live, {
        el: qp.el,
        quotes: qp,
        ready: Promise.resolve(),
        stop: () => qp.stop(),
        follow: (s: string) => {
          qp.show(s);
          paintSq(live);
        },
        state: () => {
          const keepLock = panelSymLock(live);
          return {
            ...(keepLock ? { symLock: keepLock } : {}),
            ...(live.area.link !== "desk" ? { symbol: qp.currentSymbol() } : {}),
          };
        },
      });
    } else {
      const sym = symLockInit ?? (a.link === "desk" ? symbol : ((st.symbol as string) ?? linkedFallback ?? symbol));
      const hasOwnView = typeof st.range === "string" || typeof st.size === "string";
      const myIdx = doc.areas.findIndex((x) => x.id === a.id);
      const sameChartBefore =
        !hasOwnView &&
        myIdx > 0 &&
        doc.areas.slice(0, myIdx).some((other) => {
          reconcileArea(other);
          if (other.panel !== "chart") return false;
          if (a.link !== "none" && other.link === a.link) return true;
          const mounted = lives.find((x) => x.area.id === other.id);
          const oSt = activeTabOf(other).state;
          const oSym =
            mounted?.chart?.symbol() ??
            symbolParam(typeof oSt.symLock === "string" ? oSt.symLock : null) ??
            (other.link === "desk" ? symbol : symbolParam(typeof oSt.symbol === "string" ? oSt.symbol : null) ?? (other.link !== "none" ? lastLinkSymbol(other.link) : null) ?? symbol);
          return Boolean(sym && oSym && sym === oSym);
        });
      const fallbackView = sameChartBefore ? SECOND_CHART_VIEW : START_VIEW;
      const cst: Record<string, unknown> =
        legacy(a) || fresh
          ? { ...(hasOwnView ? {} : fallbackView), ...st }
          : { ...LAYOUT_CHART, ...(hasOwnView ? {} : fallbackView), ...st };
      delete cst.symbol;
      delete cst.symLock;
      const plain = plainDeskLayout();
      const c = await chartPanel({
        symbol: sym,
        state: cst as Partial<ChartState>,
        kindOf: (s) => lives.find((l) => l.watch)?.watch?.kindOf(s) ?? "",
        onNews: (s) => {
          const nw = lives.find((l) => l.news)?.news;
          if (nw) nw.news.setSymbol(s);
          else openWindow(withParams("/w/news", "", { symbol: s }), workspaceId);
        },
        onSourceChange: () => {
          paintBudget();
          pollRef?.repaintAlerts?.();
        },
        onQuickSide: (side) => {
          const qts = lives.map((l) => ({ l, qt: l.quicktrade })).filter((x) => x.qt);
          const matched =
            qts.find((x) => x.l.area.link === live.area.link) ??
            qts.find((x) => x.qt!.currentSymbol() === c.symbol()) ??
            qts[0];
          if (!matched?.qt) return false;
          matched.qt.setSide(side);
          return true;
        },
        onState: (s2, cs) => {
          const prevTab = activeTabOf(live.area);
          const prevSig = JSON.stringify(canonSettings(prevTab.state.settings ?? null));
          const nextSettings = cs.settings && !isEmptyPartialSettings(cs.settings) ? cs.settings : null;
          const nextSig = JSON.stringify(canonSettings(nextSettings));
          const keepLock = panelSymLock(live);
          if (legacy(live.area)) {
            if (nextSettings) prevTab.state.settings = nextSettings;
            else delete prevTab.state.settings;
            live.area.state = prevTab.state;
            localStorage.setItem(SYMBOL_KEY, s2);
            write({ symbol: s2, ...chartParams(cs) });
            paintSq(live);
            paintTabs(live);
            if (prevSig !== nextSig) paintControl();
            else paintBudget();
            return;
          }
          if (live.area.link === "desk" && !keepLock) localStorage.setItem(SYMBOL_KEY, s2);
          writeState(live.area, {
            symbol: s2,
            range: cs.range,
            size: cs.size,
            type: cs.type,
            inds: cs.inds,
            ext: cs.ext,
            settings: cs.settings,
            ...(keepLock ? { symLock: keepLock } : {}),
          });
          paintSq(live);
          paintTabs(live);
          if (prevSig !== nextSig) paintControl();
        },
        symbolBox:
          plain && a.link === "desk"
            ? undefined
            : (s) => {
                void c.show(s);
                if (!panelSymLock(live)) fromPanel(live, s);
              },
        kept,
        mayOpen: () => {
          const other = openBox();
          return other && other !== live ? `An order box is open on chart ${other.n}: close it first` : null;
        },
      });
      let waiting: string | null = null;
      const pause = h("span", { class: "ws-pause", hidden: true });
      const paintPause = () => {
        pause.hidden = waiting === null;
        if (waiting !== null) {
          const s = waiting;
          clear(pause, "LINK paused: order box open ", h("button", { type: "button", class: "mini", onclick: () => ((waiting = null), paintPause(), void c.show(s)) }, `Show ${s}`));
        } else clear(pause);
      };
      c.view.menus.append(pause);
      new MutationObserver(() => {
        if (!c.boxOpen() && waiting !== null) {
          waiting = null;
          paintPause();
        }
        restyle();
        paintControl();
        boxClosed();
      }).observe(c.el, { attributes: true, attributeFilter: ["class"] });
      let pendingChartSym: string | null = null;
      let heldChartDesk: any = null;
      Object.assign(live, {
        el: c.el,
        chart: c,
        ready: Promise.resolve(),
        stop: () => c.stop(),
        setDesk: (d: any) => {
          if (live.maxHidden) heldChartDesk = d;
          else c.setDesk(d);
        },
        setMaxPaused: (on: boolean) => {
          if (on) {
            c.setPaused?.(true);
            return;
          }
          c.setPaused?.(false);
          if (heldChartDesk) {
            const d = heldChartDesk;
            heldChartDesk = null;
            c.setDesk(d);
          }
          if (pendingChartSym && pendingChartSym !== c.symbol()) {
            const s = pendingChartSym;
            pendingChartSym = null;
            void c.show(s);
          } else {
            pendingChartSym = null;
          }
        },
        follow: (s: string, linked = false) => {
          if (live.maxHidden) {
            pendingChartSym = s;
            activeTabOf(live.area).state.symbol = s;
            live.area.state = activeTabOf(live.area).state;
            return;
          }
          if (c.boxOpen() && (linked || !plainDesk())) {
            if (s !== c.symbol()) waiting = s;
            return paintPause();
          }
          void c.show(s);
        },
        state: () => {
          const cs = c.state();
          const keepLock = panelSymLock(live);
          return {
            settings: cs.settings,
            symbol: pendingChartSym ?? c.symbol(),
            ...(keepLock ? { symLock: keepLock } : {}),
            ...chartKept(cs),
          };
        },
      });
    }
    live.el.dataset.area = a.id;
    live.el.addEventListener("pointerdown", () => aimFrom(live), true);
    live.el.addEventListener("pointerdown", () => {
      activeAreaId = a.id;
    });
    live.el.addEventListener("focusin", () => {
      activeAreaId = a.id;
    });
    return live;
  }

  function chartKept(s: ChartState): Record<string, unknown> {
    return { range: s.range, size: s.size, type: s.type, inds: [...s.inds], ext: s.ext };
  }

  function refreshChartHeadings() {
    const multi = charts().length > 1;
    for (const l of lives) {
      if (l.area.panel !== "chart") continue;
      const h2 = l.el.querySelector(".wp-strip h2");
      if (!h2) continue;
      if (h2.firstChild) h2.firstChild.textContent = multi ? `3 · CHART ${l.n}` : "3 · CHART";
      h2.id = multi && l.n > 1 ? `wp-chart-${l.n}` : "wp-chart";
      l.el.setAttribute("aria-labelledby", h2.id);
    }
  }

  function tabLabelText(l: Live, tb: AreaTab, ti: number): string {
    const baseName = REGISTRY[tb.panel].name;
    if (tb.panel === "chart") {
      const sym = ti === l.area.active && l.chart ? l.chart.symbol() : ((tb.state.symbol as string) ?? (tb.link === "desk" ? symbol : ""));
      return sym ? `${baseName} · ${sym}` : baseName;
    }
    if (tb.panel === "news") {
      const sym = ti === l.area.active && l.news ? l.news.news.state().symbol : (tb.state.symbol as string | undefined);
      return sym ? `${baseName} · ${sym}` : baseName;
    }
    return baseName;
  }

  function paintTabs(l: Live) {
    reconcileArea(l.area);
    if (l.area.tabs.length <= 1) {
      l.tabsEl?.remove();
      l.tabsEl = undefined;
      return;
    }
    if (!l.tabsEl) {
      const bar = h("div", { class: "wp-tabs", role: "tablist", "aria-label": "Panel tabs" });
      bar.addEventListener("keydown", (e) => {
        const btns = [...bar.querySelectorAll<HTMLButtonElement>("button.wp-tab")];
        const cur = btns.indexOf(document.activeElement as HTMLButtonElement);
        if (cur < 0) return;
        if (e.key === "ArrowRight" || e.key === "ArrowLeft") {
          e.preventDefault();
          const next = (cur + (e.key === "ArrowRight" ? 1 : btns.length - 1)) % btns.length;
          btns[next].focus();
        } else if (e.key === "Enter" || e.key === " ") {
          e.preventDefault();
          void switchTab(l, cur);
        }
      });
      l.tabsEl = bar;
      l.el.prepend(bar);
    }
    const items = l.area.tabs.map((tb, ti) => {
      const on = ti === l.area.active;
      const sq = REGISTRY[tb.panel].linked
        ? h("span", {
            class: `ld-sq${tb.link === "none" ? " none" : ""}${tb.link === "desk" ? " desk" : ""}`,
            style: tb.link === "desk" ? "" : `background:${LINK_COLOR[tb.link]}`,
            "aria-hidden": "true",
          })
        : null;
      const tabBtn = h(
        "button",
        {
          type: "button",
          class: "wp-tab",
          role: "tab",
          "aria-selected": String(on),
          tabindex: on ? "0" : "-1",
          "data-tab": String(ti),
          onclick: () => {
            if (suppressTabClick) return;
            void switchTab(l, ti);
          },
          onpointerdown: (e: Event) => startPanelDrag(e as PointerEvent, l, ti, tabBtn),
          onauxclick: (e: Event) => {
            if ((e as MouseEvent).button === 1) {
              e.preventDefault();
              void closeTab(l, ti);
            }
          },
        },
        sq,
        tabLabelText(l, tb, ti),
      );
      const closeBtn = h(
        "button",
        {
          type: "button",
          class: "wp-tab-x",
          "aria-label": `Close ${REGISTRY[tb.panel].name} tab`,
          title: "Close tab",
          onclick: (e: Event) => {
            e.stopPropagation();
            void closeTab(l, ti);
          },
        },
        "×",
      );
      return h("span", { class: `wp-tab-wrap${on ? " on" : ""}` }, tabBtn, closeBtn);
    });
    clear(l.tabsEl, ...items);
  }

  function dress(l: Live) {
    const a = l.area;
    /** A quiet chart has no head: what stood there is in its own "⋯". */
    const inMore = calm() ? l.chart?.view.more : undefined;
    paintTabs(l);
    if (a.panel === "chart" && charts().length > 1) {
      const h2 = l.el.querySelector(".wp-strip h2");
      if (h2?.firstChild) h2.firstChild.textContent = `3 · CHART ${l.n}`;
      if (l.n > 1 && h2) {
        h2.id = `wp-chart-${l.n}`;
        l.el.setAttribute("aria-labelledby", h2.id);
      }
    }
    const sq = h("span", { class: "ld-sq", "aria-hidden": "true" });
    l.menuSq = sq;
    let linkChip: HTMLButtonElement | null = null;
    if (REGISTRY[a.panel].linked) {
      l.linkChip = makeLinkChip(REGISTRY[a.panel].name, (e) => {
        e.stopPropagation();
        openLinkLockMenu(l, inMore?.btn ?? linkChip!);
      });
      linkChip = l.linkChip.el;
    }
    paintSq(l);
    const menu = h("button", { type: "button", class: "mini wp-menu", "data-name": "This panel", "aria-haspopup": "menu", "aria-label": `${REGISTRY[a.panel].name}: show here, link, pop out` }, sq, "▾");
    menu.addEventListener("click", (e) => {
      e.stopPropagation();
      panelMenu(l, inMore?.btn ?? menu);
    });
    const maxBtn = h(
      "button",
      {
        type: "button",
        class: "mini wp-max",
        "data-name": "Full chart",
        title: "Maximize panel",
        "aria-label": "Maximize panel",
        "aria-pressed": "false",
        onclick: (e: Event) => {
          e.stopPropagation();
          toggleMaximize(l);
        },
      },
      "⤢",
    ) as HTMLButtonElement;
    l.maxBtn = maxBtn;
    const pop = REGISTRY[a.panel].popPath
      ? a.panel === "chart" && boxed() && name === DAY_TRADE
        ? popOut(() => setHref(l), "this stock")
        : popOut(() => popHref(l), popWhat(a.panel), workspaceId)
      : null;
    const stripEl = l.el.querySelector(".wp-strip") as HTMLElement | null;
    if (stripEl) {
      const ends = [...(linkChip ? [linkChip] : []), menu, maxBtn, ...(pop ? [pop] : [])];
      if (inMore) {
        if (linkChip) inMore.beside.append(linkChip);
        if (pop) pop.dataset.name = "Own window";
        inMore.keep.lastElementChild!.before(...(pop ? [pop] : []), maxBtn, menu);
        stripEl.hidden = !stripEl.querySelector(".cv-sym");
      } else if (a.panel === "chart") stripEl.append(...ends);
      else if (calm()) {
        const title = stripEl.querySelector("h2")!;
        const called = REGISTRY[a.panel].name;
        if (a.panel !== "level2") clear(title, a.panel === "askj" ? "AskJ" : called[0] + called.slice(1).toLowerCase());
        const own = stripEl.querySelector(":scope > .fold > .fold-pop");
        if (own) own.append(...ends);
        else stripEl.append(fold([...stripEl.children].slice(1).concat(ends), REGISTRY[a.panel].name).el);
        // The order column starts with its symbol: its head keeps no line of its own unless it has tabs.
        stripEl.classList.toggle("wp-bare", a.panel === "trade" && a.tabs.length === 1);
      } else {
        // One line: the tools that do not fit open from "⋯".
        const tools = [...stripEl.children].slice(1);
        stripEl.append(moreButton(stripEl, REGISTRY[a.panel].name), h("div", { class: "more-pop" }, ...tools, ...ends.filter((e) => e !== menu)), menu);
        fitRow(stripEl);
      }
      stripEl.addEventListener("pointerdown", (e) => {
        if (l.area.tabs.length !== 1 && !boxed()) return;
        const tgt = e.target as HTMLElement | null;
        if (tgt?.closest("button, a, input, select, textarea, form, .cmenu, .wp-pop")) return;
        if (boxed()) return moveBox(e as PointerEvent, l);
        startPanelDrag(e as PointerEvent, l, l.area.active, stripEl);
      });
      stripEl.addEventListener("dblclick", (e) => {
        if (!desktopOk()) return;
        const tgt = e.target as HTMLElement | null;
        if (tgt?.closest("button, a, input, select, textarea, form, .cmenu, .wp-pop")) return;
        toggleMaximize(l);
      });
    }
    paintMaximize();
  }

  function paintLock() {
    const locked = isLocked();
    setOdd(control, locked ? "locked" : detectChartGrid(doc) && !gridSync ? "Sync off" : null);
    grid.classList.toggle("ws-locked", locked);
    control.classList.toggle("ws-locked", locked);
    if (openBox() !== null) {
      clear(lockBtn, "🔒 LOCKED · ORDER BOX OPEN");
      lockBtn.setAttribute("aria-pressed", "true");
      lockBtn.title = "Layout is automatically locked while an order box is open";
      lockBtn.classList.add("locked", "auto-locked");
      return;
    }
    if (doc.locked) {
      clear(lockBtn, "🔒 LOCKED");
      lockBtn.setAttribute("aria-pressed", "true");
      lockBtn.title = "Layout is locked: tap to unlock";
      lockBtn.classList.add("locked");
      lockBtn.classList.remove("auto-locked");
      return;
    }
    clear(lockBtn, "🔓 UNLOCKED");
    lockBtn.setAttribute("aria-pressed", "false");
    lockBtn.title = "Layout is unlocked: tap to lock";
    lockBtn.classList.remove("locked", "auto-locked");
  }

  function toggleLock() {
    if (openBox()) return say(BOX_BUSY);
    if (doc.locked) delete doc.locked;
    else doc.locked = true;
    if (plainNamed()) {
      try {
        if (doc.locked) localStorage.setItem(lockKey(), "1");
        else localStorage.removeItem(lockKey());
      } catch {
      }
      if (plainDeskLayout()) {
        base = { ...withSizes(sizesOf(), design), ...(doc.locked ? { locked: true } : {}) };
        clearAreaParams();
        write({ layout: name === HOME ? null : name });
      }
    }
    changed();
  }

  function toggleMaximize(l: Live) {
    const ob = openBox();
    if (ob && ob !== l) return say(`An order box is open on chart ${ob.n}: close it first.`);
    if (ob) return say(BOX_BUSY);
    maximizedAreaId = maximizedAreaId === l.area.id ? null : l.area.id;
    restyle();
    paintControl();
  }

  function paintMaximize() {
    if (maximizedAreaId !== null && !lives.some((x) => x.area.id === maximizedAreaId)) {
      maximizedAreaId = null;
    }
    const maxOn = maximizedAreaId !== null;
    // In a narrow window a chart is full without its button: that one is left alone.
    if (maxOn || grid.classList.contains("ws-max")) setFullChart(lives.find((x) => x.area.id === maximizedAreaId && x.area.panel === "chart")?.el ?? null);
    if (grid.classList.contains("ws-max") !== maxOn) grid.classList.toggle("ws-max", maxOn);

    if (maxOn) {
      for (const lv of lives) {
        const on = maximizedAreaId === lv.area.id;
        if (lv.el.classList.contains("ws-max-on") !== on) lv.el.classList.toggle("ws-max-on", on);
        if (lv.el.classList.contains("ws-max-hide") !== !on) lv.el.classList.toggle("ws-max-hide", !on);
        if (on) {
          if (lv.maxHidden) {
            lv.maxHidden = false;
            if (!lv.paused) lv.setMaxPaused?.(false);
          }
        } else if (!lv.maxHidden) {
          const cur = activeTabOf(lv.area);
          cur.state = cleanState(cur.panel, lv.state());
          lv.area.state = cur.state;
          lv.maxHidden = true;
          if (!lv.paused) lv.setMaxPaused?.(true);
        }
        if (lv.maxBtn && lv.maxBtn.getAttribute("aria-pressed") !== String(on)) {
          clear(lv.maxBtn, on ? "⤡" : "⤢");
          const label = on ? "Restore panel" : "Maximize panel";
          lv.maxBtn.title = label;
          lv.maxBtn.setAttribute("aria-label", label);
          lv.maxBtn.setAttribute("aria-pressed", String(on));
        }
      }
      return;
    }

    const anyHidden = lives.some((lv) => lv.maxHidden);
    const runningBeforeRestore = anyHidden
      ? lives
          .filter((lv) => !lv.paused && !lv.maxHidden)
          .map((lv) => ({ areaId: lv.area.id, panel: lv.area.panel, state: lv.state() }))
      : [];
    const mountedAfterRestore: ActivePanelSpec[] = [...runningBeforeRestore];
    const avail = anyHidden ? availabilityNow() : {};

    for (const lv of [...lives]) {
      if (lv.el.classList.contains("ws-max-on")) lv.el.classList.remove("ws-max-on");
      if (lv.el.classList.contains("ws-max-hide")) lv.el.classList.remove("ws-max-hide");
      if (lv.maxBtn && lv.maxBtn.getAttribute("aria-pressed") !== "false") {
        clear(lv.maxBtn, "⤢");
        lv.maxBtn.title = "Maximize panel";
        lv.maxBtn.setAttribute("aria-label", "Maximize panel");
        lv.maxBtn.setAttribute("aria-pressed", "false");
      }
      if (!lv.maxHidden) continue;
      lv.maxHidden = false;
      if (lv.paused) continue;
      const cand: ActivePanelSpec = { areaId: lv.area.id, panel: lv.area.panel, state: lv.state() };
      const refusal = validateActivePanelsBudget(
        runningBeforeRestore,
        [...mountedAfterRestore, cand],
        { ...avail, defaultSymbol: symbol },
        serverBudget,
      );
      if (refusal) {
        pauseAreaActive(lv, refusal.broker);
        continue;
      }
      lv.setMaxPaused?.(false);
      mountedAfterRestore.push(cand);
    }
  }

  function paintSq(l: Live) {
    const lk = l.area.link;
    const symLock = panelSymLock(l);
    if (l.menuSq) paintLinkDot(l.menuSq, lk);
    if (l.linkChip) {
      l.chart?.view.more?.say("lock", symLock ? `Locked to ${symLock}` : "");
      paintLinkChip(l.linkChip, lk, symLock);
    }
  }

  function openLinkLockMenu(l: Live, at: HTMLElement) {
    const again = menuOpen?.dataset.linkFor === l.area.id;
    closeMenu();
    if (again) return;
    const box = linkMenu({
      link: l.area.link,
      lock: panelSymLock(l),
      symbol: panelCurrentSym(l),
      onLink: (k) => {
        closeMenu();
        relink(l, k);
      },
      onLock: (s) => {
        closeMenu();
        setPanelSymLock(l, s);
      },
    });
    box.dataset.linkFor = l.area.id;
    box.addEventListener("keydown", (e) => e.key === "Escape" && closeMenu());
    at.after(box);
    placeUnder(box, at);
    menuOpen = box;
  }

  function popWhat(p: PanelType): string {
    return {
      watchlist: "the watchlist",
      books: "the books",
      chart: "the chart",
      orders: "orders and positions",
      news: "the news",
      askj: "ASKJ",
      level2: "Level 2 & Tape",
      trade: "Quick Trade",
      bots: "Bot Command",
      orderentry: "Order Entry",
      quotes: "Quotes",
    }[p];
  }
  function popLinkFor(lk: AreaLink): string | null {
    if (lk !== "desk") return lk;
    const wl = link.link();
    return wl !== "none" ? wl : null;
  }
  function popHrefFromTabState(tb: AreaTab): string {
    const basePath = REGISTRY[tb.panel].popPath ?? "/w/chart";
    const st = tb.state;
    const lkParam = popLinkFor(tb.link);
    const lockParam = typeof st.symLock === "string" ? symbolParam(st.symLock) : null;
    if (tb.panel === "watchlist") return withParams(basePath, "", { list: st.list ? String(st.list) : null, link: lkParam });
    if (tb.panel === "chart") {
      const sym = lockParam ?? (st.symbol as string) ?? (tb.link === "desk" ? symbol : "SPY");
      const cs = encodeCompactSettings(st.settings as PartialChartSettings | undefined);
      return withParams(basePath, "", {
        symbol: sym,
        range: (st.range as string) ?? null,
        size: (st.size as string) ?? null,
        type: (st.type as string) ?? null,
        ind: Array.isArray(st.inds) ? st.inds.join(",") : null,
        ext: typeof st.ext === "boolean" ? (st.ext ? "1" : "0") : null,
        cs: cs || null,
        link: lkParam,
        symlock: lockParam,
      });
    }
    if (tb.panel === "news") return withParams(basePath, "", { filter: (st.filter as string) ?? null, symbol: lockParam ?? (st.symbol as string) ?? null, link: lkParam, symlock: lockParam });
    if (tb.panel === "level2") return withParams(basePath, "", { symbol: lockParam ?? (st.symbol as string) ?? symbol, tab: (st.tab as string) ?? null, link: lkParam, symlock: lockParam });
    if (tb.panel === "trade") return withParams(basePath, "", { symbol: lockParam ?? (st.symbol as string) ?? symbol, link: lkParam, symlock: lockParam });
    if (tb.panel === "orders") return withParams(basePath, "", { link: lkParam });
    return basePath;
  }

  /** One stock's part of Day trade as a window: its symbol, its color and the charts added to it. */
  function setHref(l: Live): string {
    const more = lives.filter((x) => x.chart && x !== l && x.area.link === l.area.link).map((x) => x.chart!.state());
    const kept = readKept(`${STOCK} ${l.area.link}`) !== null;
    return withParams("/", "", {
      layout: STOCK,
      w: "1",
      symbol: panelCurrentSym(l),
      link: l.area.link === "none" ? null : l.area.link,
      charts: kept || !more.length ? null : more.map((s) => `${s.range}.${s.size}`).join(","),
    });
  }

  function popHref(l: Live): string {
    const p = l.area.panel;
    if (l.paused) return popHrefFromTabState(activeTabOf(l.area));
    const lkParam = popLinkFor(l.area.link);
    const lockParam = panelSymLock(l);
    if (p === "watchlist") return withParams("/w/watchlists", "", { list: String(l.watch?.listId() || ""), link: lkParam });
    if (p === "books") return "/w/books";
    if (p === "chart") return l.chart ? withParams(chartHref(l.chart.symbol(), l.chart.state()), "", { link: lkParam, symlock: lockParam }) : popHrefFromTabState(activeTabOf(l.area));
    if (p === "orders") return withParams("/w/orders", "", { link: lkParam });
    if (p === "news") {
      const nState = l.news?.news.state();
      return l.news ? withParams("/w/news", "", { filter: nState?.filter, symbol: lockParam ?? nState?.symbol, link: lkParam, symlock: lockParam }) : popHrefFromTabState(activeTabOf(l.area));
    }
    if (p === "trade") return withParams("/w/trade", "", { symbol: lockParam ?? l.quicktrade?.currentSymbol() ?? symbol, link: lkParam, symlock: lockParam });
    if (p === "bots") return "/strategies";
    if (p === "level2") return withParams("/w/level2", "", { symbol: lockParam ?? l.level2?.symbol() ?? symbol, tab: l.level2?.state().tab ?? null, link: lkParam, symlock: lockParam });
    return "/w/askj";
  }

  function popHrefForTab(l: Live, tabIdx: number): string | null {
    reconcileArea(l.area);
    const tb = l.area.tabs[tabIdx];
    if (!tb || !REGISTRY[tb.panel].popPath) return null;
    if (tabIdx === l.area.active && !l.paused) return popHref(l);
    return popHrefFromTabState(tb);
  }

  const DRAG_IDLE_MS = 3000;
  type DropTarget = { kind: "popout" } | { kind: "dock"; areaId: string; zone: SplitSide | "center" };

  function isTypingNow(target: EventTarget | null): boolean {
    const n = target as HTMLElement | null;
    if (!n || typeof n.tagName !== "string") return false;
    const tag = n.tagName.toUpperCase();
    if (tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT" || n.isContentEditable) return true;
    if (typeof n.closest === "function" && n.closest('input, textarea, select, [contenteditable="true"]')) return true;
    return false;
  }

  function startPanelDrag(e: PointerEvent | MouseEvent, sourceLive: Live, tabIdx: number, handleEl: HTMLElement) {
    if (boxed()) return;
    if (e.button !== 0 || !desktopOk() || isTypingNow(e.target)) return;
    cancelDragNow?.();
    const startX = e.clientX;
    const startY = e.clientY;
    const pointerId = (e as PointerEvent).pointerId;
    let dragging = false;
    let popStripEl: HTMLElement | null = null;
    let zoneOverlay: HTMLElement | null = null;
    let zoneArea: Live | null = null;
    let watchdog: ReturnType<typeof setTimeout> | null = null;

    const tearDown = () => {
      if (watchdog !== null) clearTimeout(watchdog);
      watchdog = null;
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
      window.removeEventListener("pointercancel", onCancel);
      window.removeEventListener("blur", onCancel);
      window.removeEventListener("keydown", onKey, true);
      document.removeEventListener("visibilitychange", onHidden);
      handleEl.removeEventListener("lostpointercapture", onCancel);
      if (dragging && typeof pointerId === "number") {
        try {
          (handleEl as any).releasePointerCapture?.(pointerId);
        } catch {
        }
      }
      popStripEl?.remove();
      popStripEl = null;
      zoneOverlay?.remove();
      zoneOverlay = null;
      zoneArea = null;
      grid.classList.remove("ws-dragging");
      cancelDragNow = null;
    };

    const resolveDrop = (ev: PointerEvent | MouseEvent): DropTarget | null => {
      const vw = window.innerWidth;
      const vh = window.innerHeight;
      if (ev.clientX < 0 || ev.clientY < 0 || (vw > 0 && ev.clientX > vw) || (vh > 0 && ev.clientY > vh)) {
        return { kind: "popout" };
      }
      const fromPoint = typeof document.elementFromPoint === "function" ? document.elementFromPoint(ev.clientX, ev.clientY) : null;
      for (const el of [ev.target as Element | null, fromPoint]) {
        if (!el || typeof el.closest !== "function") continue;
        if (el.closest("[data-dock-pop]")) return { kind: "popout" };
        const zEl = el.closest("[data-dock-zone]") as HTMLElement | null;
        if (zEl) {
          const areaId = (zEl.closest("[data-dock-area]") as HTMLElement | null)?.dataset.dockArea;
          const zone = zEl.dataset.dockZone as SplitSide | "center" | undefined;
          if (areaId && zone) return { kind: "dock", areaId, zone };
        }
      }
      if (popStripEl) {
        const pr = popStripEl.getBoundingClientRect();
        if (pr.width > 0 && pr.height > 0 && ev.clientX >= pr.left && ev.clientX <= pr.right && ev.clientY >= pr.top && ev.clientY <= pr.bottom) {
          return { kind: "popout" };
        }
      }
      for (const lv of lives) {
        const r = lv.el.getBoundingClientRect();
        if (r.width <= 0 || r.height <= 0) continue;
        if (ev.clientX < r.left || ev.clientX > r.right || ev.clientY < r.top || ev.clientY > r.bottom) continue;
        const rx = (ev.clientX - r.left) / r.width;
        const ry = (ev.clientY - r.top) / r.height;
        if (rx < 0.24) return lv.area.id === sourceLive.area.id && sourceLive.area.tabs.length <= 1 ? null : { kind: "dock", areaId: lv.area.id, zone: "left" };
        if (rx > 0.76) return lv.area.id === sourceLive.area.id && sourceLive.area.tabs.length <= 1 ? null : { kind: "dock", areaId: lv.area.id, zone: "right" };
        if (ry < 0.24) return lv.area.id === sourceLive.area.id && sourceLive.area.tabs.length <= 1 ? null : { kind: "dock", areaId: lv.area.id, zone: "top" };
        if (ry > 0.76) return lv.area.id === sourceLive.area.id && sourceLive.area.tabs.length <= 1 ? null : { kind: "dock", areaId: lv.area.id, zone: "bottom" };
        if (lv.area.id !== sourceLive.area.id) return { kind: "dock", areaId: lv.area.id, zone: "center" };
        return null;
      }
      return null;
    };

    const paintHover = (target: DropTarget | null) => {
      popStripEl?.classList.toggle("on", target?.kind === "popout");
      const ov = zoneOverlay;
      if (ov) {
        const aid = ov.dataset.dockArea;
        for (const z of ov.querySelectorAll<HTMLElement>("[data-dock-zone]")) {
          z.classList.toggle("on", target?.kind === "dock" && target.areaId === aid && target.zone === z.dataset.dockZone);
        }
      }
    };

    const specs: { zone: SplitSide | "center"; label: string }[] = [
      { zone: "top", label: "TOP" },
      { zone: "bottom", label: "BOTTOM" },
      { zone: "left", label: "LEFT" },
      { zone: "right", label: "RIGHT" },
      { zone: "center", label: "TABS" },
    ];

    const areaUnder = (ev: PointerEvent | MouseEvent): Live | null => {
      for (const lv of lives) {
        const r = lv.el.getBoundingClientRect();
        if (r.width > 0 && r.height > 0 && ev.clientX >= r.left && ev.clientX <= r.right && ev.clientY >= r.top && ev.clientY <= r.bottom) return lv;
      }
      const fromPoint = typeof document.elementFromPoint === "function" ? document.elementFromPoint(ev.clientX, ev.clientY) : null;
      for (const el of [fromPoint, ev.target as Node | null]) {
        if (!el || !(el instanceof Node)) continue;
        const hit = lives.find((lv) => lv.el.contains(el));
        if (hit) return hit;
      }
      return null;
    };

    const showZonesFor = (lv: Live | null) => {
      if (lv && lv.area.id === sourceLive.area.id && lv.area.tabs.length <= 1) lv = null;
      if (lv === zoneArea) return;
      zoneOverlay?.remove();
      zoneOverlay = null;
      zoneArea = lv;
      if (!lv) return;
      const allowed = lv.area.id === sourceLive.area.id ? specs.filter((s) => s.zone !== "center") : specs;
      zoneOverlay = h(
        "div",
        { class: "ws-dock-zones", "data-dock-area": lv.area.id },
        ...allowed.map((s) => h("div", { class: `ws-dz ws-dz-${s.zone}`, "data-dock-zone": s.zone }, s.label)),
      );
      lv.el.append(zoneOverlay);
    };

    const armWatchdog = () => {
      if (watchdog !== null) clearTimeout(watchdog);
      watchdog = setTimeout(() => {
        if (typeof document !== "undefined") onCancel();
      }, DRAG_IDLE_MS);
    };

    const onHidden = () => {
      if (document.visibilityState === "hidden") onCancel();
    };

    const enterDrag = () => {
      dragging = true;
      closeMenu();
      suppressTabClick = true;
      if (typeof pointerId === "number") {
        try {
          (handleEl as any).setPointerCapture?.(pointerId);
        } catch {
        }
      }
      grid.classList.add("ws-dragging");
      const draggedTab = sourceLive.area.tabs[tabIdx];
      const pName = draggedTab ? REGISTRY[draggedTab.panel].name : "PANEL";
      popStripEl = h("div", { class: "ws-pop-strip", "data-dock-pop": "1" }, `POP OUT TO WINDOW · ${pName}`);
      document.body.append(popStripEl);
      window.addEventListener("blur", onCancel);
      document.addEventListener("visibilitychange", onHidden);
      handleEl.addEventListener("lostpointercapture", onCancel);
      window.addEventListener("keydown", onKey, true);
    };

    const onMove = (m: PointerEvent | MouseEvent) => {
      if (!dragging) {
        if (Math.hypot(m.clientX - startX, m.clientY - startY) < 6) return;
        if (openBox()) {
          tearDown();
          say(BOX_BUSY);
          return;
        }
        if (isLocked()) {
          tearDown();
          say(LOCKED_WORDS);
          return;
        }
        enterDrag();
      }
      m.preventDefault();
      armWatchdog();
      showZonesFor(areaUnder(m));
      paintHover(resolveDrop(m));
    };

    const onKey = (k: KeyboardEvent) => {
      if (k.key !== "Escape") return;
      k.preventDefault();
      k.stopPropagation();
      tearDown();
      setTimeout(() => {
        suppressTabClick = false;
      }, 0);
    };

    const onCancel = () => {
      tearDown();
      setTimeout(() => {
        suppressTabClick = false;
      }, 0);
    };

    const onUp = (u: PointerEvent | MouseEvent) => {
      if (!dragging) {
        tearDown();
        return;
      }
      const drop = resolveDrop(u);
      tearDown();
      setTimeout(() => {
        suppressTabClick = false;
      }, 0);
      if (drop) void applyDrop(sourceLive, tabIdx, drop);
    };

    cancelDragNow = onCancel;
    armWatchdog();
    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
    window.addEventListener("pointercancel", onCancel);
  }

  async function applyDrop(sourceLive: Live, sourceTabIdx: number, drop: DropTarget) {
    if (openBox()) return say(BOX_BUSY);
    if (isLocked()) return say(LOCKED_WORDS);
    if (!lives.includes(sourceLive)) return;
    reconcileArea(sourceLive.area);
    const dragged = sourceLive.area.tabs[sourceTabIdx];
    if (!dragged) return;

    if (drop.kind === "popout") {
      const href = popHrefForTab(sourceLive, sourceTabIdx);
      if (!href) return say(`${REGISTRY[dragged.panel].name} cannot open in its own window.`);
      const alreadyActiveHere = sourceTabIdx === sourceLive.area.active && !sourceLive.paused;
      if (!alreadyActiveHere) {
        const popRefusal = validateNextActivePanels([
          ...activePanelsForBudget(),
          specForCandidate("_pop", dragged.panel, dragged.link, dragged.state),
        ]);
        if (popRefusal) return say(popRefusal.reason);
      }
      openWindow(href, workspaceId);
      if (sourceLive.area.tabs.length > 1) {
        await closeTab(sourceLive, sourceTabIdx);
      }
      return;
    }

    for (const lv of lives) {
      const t = activeTabOf(lv.area);
      t.state = cleanState(t.panel, lv.state());
      lv.area.state = t.state;
    }

    const trial = copyDoc(doc);
    const sArea = trial.areas.find((a) => a.id === sourceLive.area.id);
    const tArea = trial.areas.find((a) => a.id === drop.areaId);
    if (!sArea || !tArea) return;
    reconcileArea(sArea);
    reconcileArea(tArea);
    const movedTab = sArea.tabs[sourceTabIdx];
    if (!movedTab) return;

    let focusAreaId = drop.areaId;

    if (drop.zone === "center") {
      if (sArea.id === tArea.id) return;
      if (tArea.tabs.length >= TABS_MAX) return say(`At most ${TABS_MAX} tabs in one area.`);
      if (sArea.tabs.length > 1) {
        sArea.tabs.splice(sourceTabIdx, 1);
        if (sourceTabIdx < sArea.active) sArea.active--;
        sArea.active = Math.min(sArea.active, sArea.tabs.length - 1);
        reconcileArea(sArea);
      } else if (!removeAreaFromDoc(trial, sArea.id)) {
        return;
      }
      tArea.tabs.push({ id: nextTabId(tArea), panel: movedTab.panel, link: movedTab.link, state: cleanState(movedTab.panel, movedTab.state) });
      tArea.active = tArea.tabs.length - 1;
      reconcileArea(tArea);
      focusAreaId = tArea.id;
    } else {
      if (sArea.id === tArea.id && sArea.tabs.length <= 1) return;
      const targetLive = lives.find((x) => x.area.id === drop.areaId);
      const r = targetLive?.el.getBoundingClientRect();
      const rect = r && r.width > 0 && r.height > 0 ? { width: r.width, height: r.height } : undefined;
      if (sArea.tabs.length > 1) {
        sArea.tabs.splice(sourceTabIdx, 1);
        if (sourceTabIdx < sArea.active) sArea.active--;
        sArea.active = Math.min(sArea.active, sArea.tabs.length - 1);
        reconcileArea(sArea);
      } else if (!removeAreaFromDoc(trial, sArea.id)) {
        return;
      }
      const split = splitAreaInDoc(
        trial,
        drop.areaId,
        drop.zone,
        { panel: movedTab.panel, link: movedTab.link, state: cleanState(movedTab.panel, movedTab.state) },
        rect,
      );
      if (!split.ok) return say(split.why);
      focusAreaId = split.area.id;
    }

    const valid = readLayout(trial);
    if (!valid.ok) return say(`Cannot dock here: ${valid.why}.`);

    const trialActive = trial.areas
      .filter((ta) => {
        const prev = lives.find((x) => x.area.id === ta.id);
        return !(prev?.paused && ta.id !== sourceLive.area.id && ta.id !== drop.areaId && ta.id !== focusAreaId);
      })
      .map((ta) => {
        const nt = activeTabOf(ta);
        return specForCandidate(ta.id, nt.panel, nt.link, nt.state);
      });
    const budgetRefusal = validateActivePanelsBudget([], trialActive, { ...availabilityNow(), defaultSymbol: symbol }, serverBudget);
    if (budgetRefusal) return say(budgetRefusal.reason);

    doc = trial;
    activeAreaId = focusAreaId;
    leavePlain();
    clearAreaParams();
    if (await render(false)) {
      showCharts();
      for (const lv of lives) writeState(lv.area, activeTabOf(lv.area).state);
      changed();
    }
  }

  async function onDockBack(m: any) {
    if (!m || m.type !== "dock-back") return;
    if (typeof m.id !== "string" || m.id.length < 8 || m.id.length > 128) return;
    const opId = typeof m.opId === "string" ? m.opId : m.id;
    if (opId.length < 8 || opId.length > 128) return;
    if (typeof m.from !== "string" || !m.from) return;
    if (typeof m.target !== "string" || m.target !== workspaceId) return;
    if (typeof m.ts !== "number" || !Number.isFinite(m.ts)) return;
    const ackTtl = typeof m.ttl === "number" && m.ttl > 0 && m.ttl <= DOCK_TTL_MS ? m.ttl : DOCK_TTL_MS;
    const commitBudget =
      typeof m.commitTtl === "number" && m.commitTtl > 0 && m.commitTtl <= DOCK_COMMIT_MS
        ? m.commitTtl
        : Math.min(DOCK_COMMIT_MS, ackTtl);
    const commitDeadlineAt = m.ts + commitBudget;
    const ackDeadlineAt = m.ts + ackTtl;
    const now = Date.now();
    if (now - m.ts < -DOCK_TTL_MS || now >= ackDeadlineAt) return;

    if (!hasDockLocks()) return;
    for (const [k, seenAt] of seenDockIds) {
      if (now - seenAt > 60_000) seenDockIds.delete(k);
    }
    const deliveryKey = `${m.id}:${typeof m.seq === "number" && Number.isFinite(m.seq) ? m.seq : m.ts}`;
    if (seenDockIds.has(deliveryKey)) return;
    seenDockIds.set(deliveryKey, now);

    if (!(await claimDockRequest(deliveryKey))) return;
    if (Date.now() >= ackDeadlineAt) return;

    const reply = (ok: boolean, reason?: string, ackTs = Date.now()) => {
      if (ackTs >= ackDeadlineAt) return;
      bus(DOCK_BUS).post({
        type: "dock-ack",
        id: m.id,
        opId,
        ...(typeof m.seq === "number" && Number.isFinite(m.seq) ? { seq: m.seq } : {}),
        to: m.from,
        workspaceId,
        ts: ackTs,
        ok,
        ...(reason ? { reason } : {}),
      });
    };

    while (inFlightDockOps.has(opId)) {
      await inFlightDockOps.get(opId);
    }
    if (Date.now() >= ackDeadlineAt) return;
    if (root.isConnected && committedDockOps.has(opId)) {
      return reply(true, undefined, Date.now());
    }
    if (Date.now() >= commitDeadlineAt) return;

    let doneFlight!: () => void;
    const flight = new Promise<void>((r) => (doneFlight = r));
    inFlightDockOps.set(opId, flight);
    try {
      if (typeof m.panel !== "string" || !PANEL_TYPES.includes(m.panel as PanelType)) {
        return reply(false, "Unknown panel type.");
      }
      if (openBox()) return reply(false, BOX_BUSY);
      if (isLocked()) return reply(false, LOCKED_WORDS);
      const panel = m.panel as PanelType;
      const rawLink = typeof m.link === "string" ? m.link : "";
      const linkToUse: AreaLink = REGISTRY[panel].linked ? (AREA_LINKS.includes(rawLink as AreaLink) ? (rawLink as AreaLink) : "1") : "desk";
      const st = cleanState(panel, typeof m.state === "object" && m.state ? (m.state as Record<string, unknown>) : {});

      if (!REGISTRY[panel].many) {
        const existing = hasPanel(panel);
        if (existing) {
          const lv = lives.find((x) => x.area === existing.area);
          if (!lv) return reply(false, "Target area is not mounted in workspace.");
          const existingRefusal = validateNextActivePanels(
            [
              ...activePanelsForBudget().filter((x) => x.areaId !== existing.area.id),
              specForCandidate(existing.area.id, panel, linkToUse, st),
            ],
            [existing.area.id],
          );
          if (existingRefusal) return reply(false, existingRefusal.reason);
          const cur = activeTabOf(existing.area);
          cur.state = cleanState(cur.panel, lv.state());
          existing.area.state = cur.state;
          const prevSnap = snapshotArea(existing.area);
          let rolledBack = false;
          const rollback = () => {
            if (rolledBack) return;
            rolledBack = true;
            restoreArea(existing.area, prevSnap);
          };
          existing.area.tabs[existing.tabIndex].state = st;
          if (REGISTRY[panel].linked) existing.area.tabs[existing.tabIndex].link = linkToUse;
          existing.area.active = existing.tabIndex;
          reconcileArea(existing.area);
          const res = await mountAreaActive(lv, false, true, commitDeadlineAt, rollback);
          if (!res.ok || !lives.includes(res.live) || !res.live.el.isConnected) {
            rollback();
            if (!res.ok && res.timedOut) return;
            return reply(false, res.ok ? "Panel could not be mounted in workspace." : res.reason);
          }
          activeAreaId = existing.area.id;
          forceDirty = true;
          leavePlain();
          writeState(existing.area, activeTabOf(existing.area).state);
          changed();
          rememberCommittedDockOp(opId, res.committedAt);
          return reply(true, undefined, res.committedAt);
        }
      }

      if (totalPanels(doc) >= PANELS_MAX) return reply(false, `At most ${PANELS_MAX} panels in one layout.`);
      const targetLive = lives.find((x) => x.area.id === activeAreaId && x.area.tabs.length < TABS_MAX) ?? lives.find((x) => x.area.tabs.length < TABS_MAX);
      if (!targetLive) return reply(false, `At most ${TABS_MAX} tabs in one area.`);

      const res = await addTab(targetLive, panel, { link: linkToUse, state: st, quiet: true, deadlineAt: commitDeadlineAt });
      if (!res.ok || !lives.includes(res.live) || !res.live.el.isConnected) {
        if (!res.ok && res.timedOut) return;
        return reply(false, res.ok ? "Panel could not be mounted in workspace." : res.reason);
      }
      activeAreaId = targetLive.area.id;
      forceDirty = true;
      changed();
      rememberCommittedDockOp(opId, res.committedAt);
      reply(true, undefined, res.committedAt);
    } finally {
      inFlightDockOps.delete(opId);
      doneFlight();
    }
  }
  const offDock = bus(DOCK_BUS).on((m) => void onDockBack(m));

  function popHrefForType(p: PanelType): string | null {
    const existing = lives.find((x) => x.area.panel === p);
    if (existing) return popHref(existing);
    if (p === "chart") return withParams("/w/chart", "", { symbol });
    return REGISTRY[p].popPath;
  }

  const isHiddenByMaximize = (areaId: string) => maximizedAreaId !== null && maximizedAreaId !== areaId;

  function activePanelsForBudget(): ActivePanelSpec[] {
    return lives
      .filter((l) => !l.paused && !l.maxHidden && !isHiddenByMaximize(l.area.id))
      .map((l) => ({ areaId: l.area.id, panel: l.area.panel, state: l.state() }));
  }

  function watchSourceNow(): "alpaca" | "webull" | "moomoo" | "schwab_ibkr" {
    if (watchSrcRuntime) return watchSrcRuntime;
    const savedWatch = localStorage.getItem(WL_SRC_KEY);
    if (savedWatch === "alpaca") return "alpaca";
    if (savedWatch === "moomoo") return "moomoo";
    if (savedWatch === "") return "schwab_ibkr";
    if (webullStNow?.usable) return "webull";
    if (moomooStNow?.usable) return "moomoo";
    if (alpacaStNow?.usable) return "alpaca";
    return "schwab_ibkr";
  }

  function availabilityNow(): BrokerAvailability {
    const schwabSignedIn = serverBudget?.schwab?.signed_in ?? (schwabSignedInNow || lives.some((l) => l.chart?.state().source === "schwab"));
    const liveChart = lives.find((l) => l.chart && !l.paused && !l.maxHidden)?.chart;
    const resolvedChart =
      liveChart?.state().source ??
      (typeof sourceOf === "function"
        ? sourceOf(schwabStNow ?? ({ signed_in: schwabSignedIn } as SchwabStatus), { webull: webullStNow, moomoo: moomooStNow, alpaca: alpacaStNow })
        : schwabSignedIn
          ? "schwab"
          : "ibkr");
    return {
      schwabSignedIn,
      schwabCooling: serverBudget?.schwab?.cooling ?? null,
      ibkrConnected: lastDesk?.connection ? Boolean(lastDesk.connection.ok) : true,
      ibkrQuiet: serverBudget?.ibkr?.quiet ?? false,
      webullConfigured: serverBudget?.webull?.configured ?? false,
      chartSource: resolvedChart,
      watchSource: watchSourceNow(),
    };
  }

  async function readChartSources() {
    const [sw, wb, mm, al] = await Promise.all([
      schwabStatus(),
      typeof webullStatus === "function" ? webullStatus() : Promise.resolve(null),
      typeof moomooStatus === "function" ? moomooStatus() : Promise.resolve(null),
      typeof alpacaStatus === "function" ? alpacaStatus() : Promise.resolve(null),
    ]);
    schwabStNow = sw;
    webullStNow = wb ?? null;
    moomooStNow = mm ?? null;
    alpacaStNow = al ?? null;
    if (typeof sw?.signed_in === "boolean") schwabSignedInNow = sw.signed_in;
  }

  function specForCandidate(areaId: string, panel: PanelType, linkVal: AreaLink, rawState: Record<string, unknown>, isLegacy = false): ActivePanelSpec {
    if (panel === "chart") {
      const sym = linkVal === "desk" ? symbol : ((rawState.symbol as string) ?? symbol);
      const cst = isLegacy ? { ...rawState } : { ...LAYOUT_CHART, ...rawState };
      return { areaId, panel, state: { ...cst, symbol: sym } };
    }
    return { areaId, panel, state: { ...rawState } };
  }

  function validateNextActivePanels(nextActive: ActivePanelSpec[], excludeAreaIds: string[] = []): BudgetRefusal | null {
    const avail = availabilityNow();
    const current = excludeAreaIds.length
      ? activePanelsForBudget().filter((x) => !excludeAreaIds.includes(x.areaId))
      : activePanelsForBudget();
    return validateActivePanelsBudget(current, nextActive, { ...avail, defaultSymbol: symbol }, serverBudget);
  }

  function budgetProblemFor(panel: PanelType, st: Record<string, unknown>, excludeAreaId?: string, linkVal: AreaLink = "none"): string | null {
    const baseSet = excludeAreaId ? activePanelsForBudget().filter((x) => x.areaId !== excludeAreaId) : activePanelsForBudget();
    const nextSet = [...baseSet, specForCandidate(excludeAreaId ?? "_new", panel, linkVal, st)];
    return validateNextActivePanels(nextSet, excludeAreaId ? [excludeAreaId] : [])?.reason ?? null;
  }

  async function readBudget() {
    if (document.hidden) return;
    const r = await get("/api/data-budget");
    if (errorOf(r) || !r.data) return;
    serverBudget = r.data as ServerBudget;
    if (typeof serverBudget.schwab?.signed_in === "boolean") {
      schwabSignedInNow = serverBudget.schwab.signed_in;
    }
    paintBudget();
  }

  function paintBudget() {
    const avail = availabilityNow();
    const hidden = Boolean(document.hidden);
    const b = projectWorkspaceBudget(activePanelsForBudget(), { ...avail, defaultSymbol: symbol }, serverBudget, hidden);
    const seg = (label: string, used: number, ceiling: number) => {
      const ratio = ceiling > 0 ? used / ceiling : 0;
      const state = used >= ceiling && ceiling > 0 ? "full" : ratio >= 0.8 ? "high" : "ok";
      const tag = state === "full" ? " FULL" : state === "high" ? " HIGH" : "";
      return h("span", { class: `ws-bseg ${state}` }, `${label} ${used}/${ceiling}${tag}`);
    };
    const parts: (Node | string)[] = [
      h("span", { class: "label" }, "BUDGET:"),
      " ",
      seg("SCHWAB", b.schwab.used, b.schwab.ceiling),
      " · ",
      seg("IBKR", b.ibkr.used, b.ibkr.ceiling),
    ];
    if (serverBudget?.webull?.configured) {
      parts.push(" · ", seg("WEBULL", b.webull.used, b.webull.ceiling));
    }
    clear(budgetPill, ...parts);
    const full = budgetPill.querySelector(".full")?.textContent?.split(" ")[0];
    setOdd(budgetPill, full ? "budget full" : budgetPill.querySelector(".high") ? "budget high" : null, true);
    if (full) remark("budget.full", `The data budget for ${full} is full: a new panel of it waits until another is closed.`, { still: () => budgetPill.querySelector(".full") !== null });

    const reserved = serverBudget?.schwab?.ticket_reserved ?? 18;
    const coolNote = avail.schwabCooling ? ` · 429 cooldown: ${avail.schwabCooling}` : "";
    const quietNote = avail.ibkrQuiet ? " · Gateway quiet window (8:20–9:35 am NY)" : "";
    const lines: string[] = [
      `Schwab: ${b.schwab.used}/${b.schwab.ceiling} reads/min (projected ${b.schwab.projected}, server 1m ${b.schwab.serverUsed}; ${reserved}/min kept aside for orders${coolNote}).`,
      `IBKR: ${b.ibkr.used}/${b.ibkr.ceiling} reads/min (projected ${b.ibkr.projected}, server 1m ${b.ibkr.serverUsed}${quietNote}).`,
    ];
    if (serverBudget?.webull?.configured) {
      lines.push(`Webull: ${b.webull.used}/${b.webull.ceiling} HTTP/min (${serverBudget.webull.stream_connected ? "stream connected" : "stream idle"}).`);
    } else {
      lines.push("Webull: not configured (300 HTTP/min ceiling once Level 2 stream is enabled).");
    }
    if (serverBudget?.alpaca) {
      lines.push(`Alpaca: ${serverBudget.alpaca.scanner_used ?? 0}/${serverBudget.alpaca.scanner_limit ?? 6} scanner reads/min (movers, most active, overnight prices).`);
    }
    if (serverBudget?.webull_scanner) {
      lines.push(`Webull scanner: ${serverBudget.webull_scanner.scanner_used ?? 0}/${serverBudget.webull_scanner.scanner_limit ?? 2} reads/min (gainers, losers).`);
    }
    if (serverBudget?.webull_copy) {
      lines.push(`Webull list copy: ${serverBudget.webull_copy.used ?? 0}/${serverBudget.webull_copy.limit ?? 10} requests/min (the daily list's watchlist).`);
    }
    if (hidden) {
      lines.push("Window hidden: panels in this window contribute 0 projected reads/min.");
    }
    const items = [...b.schwab.items, ...b.ibkr.items, ...b.webull.items];
    if (items.length) {
      lines.push("Active panel reads:");
      for (const it of items) {
        lines.push(`• ${it.areaId} ${REGISTRY[it.panel].name}: ${it.shared ? "0/min (shared)" : `${it.readsPerMin}/min`} — ${it.words}`);
      }
    }
    for (const lv of lives) {
      if (lv.paused) {
        lines.push(`• ${lv.area.id} ${REGISTRY[lv.area.panel].name}: paused (${lv.pausedBroker} data budget full)`);
      } else if (lv.maxHidden) {
        lines.push(`• ${lv.area.id} ${REGISTRY[lv.area.panel].name}: 0/min (paused while another panel is maximized)`);
      }
    }
    const tip = budgetHelp.querySelector(".hint-tip");
    if (tip) tip.textContent = lines.join("\n");
  }

  function effectiveAreaStateForBudget(a: Area, fromUrl: boolean): Record<string, unknown> {
    const st = startState(a, fromUrl);
    if (a.panel === "chart") {
      const sym = a.link === "desk" ? symbol : ((st.symbol as string) ?? symbol);
      const cst = legacy(a) ? { ...st } : { ...LAYOUT_CHART, ...st };
      return { ...cst, symbol: sym };
    }
    return st;
  }

  function makePaused(a: Area, n: number, brokerName: string, fromUrl: boolean): Live {
    const st = startState(a, fromUrl);
    const keptState: Record<string, unknown> =
      a.panel === "chart"
        ? {
            ...(activeTabOf(a).state.settings ? { settings: activeTabOf(a).state.settings } : {}),
            ...LAYOUT_CHART,
            ...st,
            symbol: a.link === "desk" ? symbol : ((st.symbol as string) ?? symbol),
          }
        : { ...st };
    const live = { area: a, n, paused: true, pausedBroker: brokerName } as Live;
    const resumeSay = h("p", { class: "ws-paused-say small", role: "status", "aria-live": "polite" });
    const resumeBtn = h(
      "button",
      {
        type: "button",
        class: "button mini ws-resume-btn",
        onclick: () => void resumePaused(live, resumeSay),
      },
      "Resume",
    );
    const numNo = a.panel === "chart" ? 3 : REGISTRY[a.panel].n;
    const areaCls = a.panel === "watchlist" ? "watch" : a.panel === "askj" ? "claude" : a.panel;
    const el = wpanel(
      numNo,
      REGISTRY[a.panel].name,
      areaCls,
      [],
      h(
        "div",
        { class: "ws-paused-box" },
        h("p", { class: "ws-paused-msg", role: "status" }, `Paused: ${brokerName} data budget full`),
        h("p", { class: "dim small ws-paused-sub" }, "Close or pause another panel to free room, then press Resume."),
        resumeBtn,
        resumeSay,
      ),
    );
    el.classList.add("ws-paused-panel");
    el.dataset.area = a.id;
    el.addEventListener("pointerdown", () => {
      activeAreaId = a.id;
    });
    el.addEventListener("focusin", () => {
      activeAreaId = a.id;
    });
    Object.assign(live, {
      el,
      ready: Promise.resolve(),
      stop: () => {},
      follow: (s: string) => {
        if (a.panel === "chart" || a.panel === "news") keptState.symbol = s;
      },
      state: () => ({ ...keptState }),
    });
    return live;
  }

  async function resumePaused(l: Live, resumeSay: HTMLElement) {
    if (openBox()) {
      clear(resumeSay, BOX_BUSY);
      return say(BOX_BUSY);
    }
    await Promise.all([readBudget(), readChartSources()]);
    if (openBox() || !lives.includes(l)) return;
    const a = l.area;
    reconcileArea(a);
    const candState = l.state();
    const why = budgetProblemFor(a.panel, candState);
    if (why) {
      clear(resumeSay, why);
      return say(why);
    }
    const cur = activeTabOf(a);
    cur.state = cleanState(cur.panel, candState);
    a.state = cur.state;
    const mounted = await mountAreaActive(l, false, true);
    if (!mounted.ok) {
      clear(resumeSay, mounted.reason);
      return say(mounted.reason);
    }
    say("");
    paintControl();
  }

  async function buildLayoutLives(fromUrl: boolean): Promise<Live[]> {
    const built: Live[] = [];
    const mountedForBudget: ActivePanelSpec[] = [];
    const budgetSnap = serverBudget;
    let k = 0;
    for (const a of doc.areas) {
      reconcileArea(a);
      const n = a.panel === "chart" ? ++k : 0;
      const candState = effectiveAreaStateForBudget(a, fromUrl);
      const ctx = { ...availabilityNow(), defaultSymbol: symbol };
      const candSpec: ActivePanelSpec = { areaId: a.id, panel: a.panel, state: candState };
      // The first chart is what the page is for: it always opens.
      const refusal =
        n !== 1 && REGISTRY[a.panel].cost(candState, ctx).length > 0
          ? validateActivePanelsBudget([], [...mountedForBudget, candSpec], ctx, budgetSnap)
          : null;
      if (refusal) {
        built.push(makePaused(a, n, refusal.broker, fromUrl));
        continue;
      }
      const made = await make(a, n, false, fromUrl);
      if (made.chart?.state().source === "schwab") schwabSignedInNow = true;
      built.push(made);
      mountedForBudget.push(candSpec);
    }
    return built;
  }

  function openCatalog(forAreaId?: string) {
    if (!desktopOk()) return;
    if (openBox()) return say(BOX_BUSY);
    if (isLocked()) return say(LOCKED_WORDS);
    catHandle?.close();
    catHandle = openPanelCatalog(
      {
        doc: () => doc,
        activeAreaId: () => (doc.areas.some((a) => a.id === activeAreaId) ? activeAreaId : (doc.areas[0]?.id ?? "a1")),
        symbol: () => symbol,
        availability: () => availabilityNow(),
        budgetProblem: (p, st, replaceAreaId) => {
          const area = replaceAreaId ? doc.areas.find((x) => x.id === replaceAreaId) : undefined;
          const linkVal: AreaLink = REGISTRY[p].linked ? (area?.link && area.link !== "desk" ? area.link : "none") : "desk";
          return budgetProblemFor(p, st, replaceAreaId, linkVal);
        },
        budgetImpactWords: (costs: PanelCost[]) => {
          if (!costs.length) return "+0 broker reads/min";
          const avail = availabilityNow();
          const cur = projectWorkspaceBudget(activePanelsForBudget(), { ...avail, defaultSymbol: symbol }, serverBudget, false);
          const b = costs[0].broker;
          const sum = costs.reduce((acc, c) => acc + c.readsPerMin, 0);
          const bucket = cur[b];
          const label = b === "schwab" ? "Schwab" : b === "ibkr" ? "IBKR" : "Webull";
          return `up to +${sum} ${label} reads/min (now ${bucket.used} / ${bucket.ceiling})`;
        },
        hasPanel: (p) => hasPanel(p),
        jumpToPanel: async (p) => {
          const found = hasPanel(p);
          if (!found) return;
          activeAreaId = found.area.id;
          const lv = lives.find((x) => x.area === found.area);
          if (lv && found.tabIndex !== found.area.active) await switchTab(lv, found.tabIndex);
          const nowLv = lives.find((x) => x.area === found.area);
          (nowLv?.el.querySelector("button, input, select, a") as HTMLElement | null)?.focus();
        },
        addAsTab: async (areaId, p) => {
          const lv = lives.find((x) => x.area.id === areaId) ?? lives[0];
          if (!lv) return "No target area.";
          const res = await addTab(lv, p, { quiet: true });
          return res.ok ? null : res.reason;
        },
        addAsSplit: async (areaId, p) => addPanelSplit(areaId, p),
        popHrefFor: (p) => popHrefForType(p),
        workspaceId: () => workspaceId,
      },
      forAreaId,
    );
  }

  async function addPanelSplit(areaId: string, panel: PanelType, stack?: { symbol: string; state: Record<string, unknown> }): Promise<string | null> {
    if (openBox()) return BOX_BUSY;
    if (isLocked()) return LOCKED_WORDS;
    if (!REGISTRY[panel].many && hasPanel(panel)) return `${REGISTRY[panel].name} is on this layout already.`;
    const bWhy = budgetProblemFor(panel, stack ? { ...stack.state, symbol: stack.symbol } : { symbol });
    if (bWhy) return bWhy;
    const target = doc.areas.find((a) => a.id === areaId) ?? doc.areas[0];
    if (!target) return "No target area.";
    for (const l of lives) {
      const t = activeTabOf(l.area);
      t.state = cleanState(t.panel, l.state());
      l.area.state = t.state;
    }
    const targetLive = lives.find((x) => x.area === target);
    const rect = targetLive?.el.getBoundingClientRect();
    const canRight = target.colSpan >= 2 || doc.cols.length < 6;
    const side = stack ? "bottom" : canRight ? "right" : "bottom";
    const added = stack
      ? { panel, link: boxed() ? target.link : ("none" as const), state: { ...stack.state, symbol: stack.symbol } }
      : { panel, link: REGISTRY[panel].linked ? target.link : ("desk" as const), state: {} };
    const before = boxed() ? placed() : null;
    let split = splitAreaInDoc(doc, target.id, side, added, !before && rect && rect.width > 0 && rect.height > 0 ? { width: rect.width, height: rect.height } : undefined);
    // A box has its own place: any part of the layout's columns does for it.
    for (const a of before ? [...doc.areas] : []) for (const s of ["right", "bottom"] as const) if (!split.ok) split = splitAreaInDoc(doc, a.id, s, added);
    if (!split.ok) return split.why;
    const madeId = split.area.id;
    leavePlain();
    const made = await make(split.area, 0, true, false);
    if (openBox()) {
      made.stop();
      removeAreaFromDoc(doc, split.area.id);
      return REBUILD_WAITS_NOW;
    }
    if (before) boxShares = toShares(halve(before, doc, target.id, madeId, together), roomNow());
    undos = [];
    lives.push(made);
    renumber();
    handles.before(made.el);
    dress(made);
    refreshChartHeadings();
    if (lastDesk) made.setDesk?.(lastDesk);
    void made.ready;
    if (made.chart) void made.chart.show(stack?.symbol ?? (made.area.link === "desk" ? symbol : made.chart.symbol()));
    activeAreaId = split.area.id;
    writeState(split.area, activeTabOf(split.area).state);
    changed();
    return null;
  }

  let menuOpen: HTMLElement | null = null;
  const closeMenu = () => {
    menuOpen?.remove();
    menuOpen = null;
  };
  const onDocClick = (e: Event) => {
    if (menuOpen && !menuOpen.contains(e.target as Node)) closeMenu();
    if (!gridWrap.contains(e.target as Node)) {
      gridPop.hidden = true;
      gridBtn.setAttribute("aria-expanded", "false");
    }
  };
  document.addEventListener("click", onDocClick);

  /** A chart of another size in this stock's part, in the room of the chart added last or of this one. */
  async function addChart(l: Live, range: string, size: string) {
    const same = lives.filter((x) => x.chart && x.area.link === l.area.link);
    const last = same.at(-1);
    const at = same.length > 1 && last ? last : (same[0] ?? l);
    const why = await addPanelSplit(at.area.id, "chart", { symbol: panelCurrentSym(l), state: { range, size } });
    if (why) say(why);
  }

  function boxItems(l: Live): HTMLElement[] {
    const item = (words: string, fn: () => void, more: Record<string, string> = {}) =>
      h("button", { type: "button", class: "mini", role: "menuitem", ...more, onclick: () => (closeMenu(), fn()) }, words);
    const day = name === DAY_TRADE;
    const linked = l.area.link !== "desk" && l.area.link !== "none";
    return [
      h("span", { class: "label" }, "Add a chart"),
      item("15 min", () => void addChart(l, "1D", "15m")),
      item("Hourly", () => void addChart(l, "1M", "1h")),
      item("Daily", () => void addChart(l, "1Y", "1D")),
      item("Weekly", () => void addChart(l, "5Y", "1W")),
      ...(day ? [h("span", { class: "label" }, "Own window")] : []),
      ...(day && linked ? [item("This stock", () => openWindow(setHref(lives.find((x) => x.chart && x.area.link === l.area.link) ?? l)))] : []),
      ...(day ? [item("Every stock", () => DAY_LINKS.forEach((n) => { const c = lives.find((x) => x.chart && x.area.link === n); if (c) openWindow(setHref(c)); }))] : []),
      h("span", { class: "label" }, "Boxes"),
      ...(day
        ? [
            item(
              "Move together",
              () => {
                boxesApart = !boxesApart;
                keepBoxed();
              },
              { role: "menuitemcheckbox", "aria-checked": String(!boxesApart) },
            ),
          ]
        : []),
      ...(undos.length
        ? [
            item("Undo", () => {
              if (openBox()) return say(BOX_BUSY);
              undos.pop()?.();
            }),
          ]
        : []),
      item("Lock", toggleLock, { role: "menuitemcheckbox", "aria-checked": String(Boolean(doc.locked)) }),
      item("Put back", () => {
        if (openBox()) return say(BOX_BUSY);
        const names = name === STOCK ? [keptName(), STOCK] : [keptName()];
        const were = names.map((n) => readKept(n));
        const all = (to: (typeof were)[number][]) => {
          names.forEach((n, i) => writeKept(n, to[i]));
          return useLayout(name);
        };
        void all(names.map(() => null)).then((why) => {
          if (!why && were[0]) undos = [() => void all(were)];
        });
      }),
    ];
  }

  function panelMenu(l: Live, at: HTMLElement) {
    const again = menuOpen?.dataset.for === l.area.id;
    closeMenu();
    if (again) return;
    const a = l.area;
    const types = PANEL_TYPES.filter((t) => t !== a.panel);
    const box = h(
      "div",
      { class: "wp-pop", role: "menu", "data-for": a.id },
      ...(boxed() ? boxItems(l) : []),
      h("span", { class: "label" }, "Show here"),
      ...types.map((t) =>
        h(
          "button",
          {
            type: "button",
            class: "mini",
            role: "menuitem",
            onclick: () => {
              closeMenu();
              showHere(l, t);
            },
          },
          REGISTRY[t].name,
        ),
      ),
      REGISTRY[a.panel].linked ? h("span", { class: "label" }, "Link") : null,
      ...(REGISTRY[a.panel].linked
        ? AREA_LINKS.map((k) =>
            h(
              "button",
              {
                type: "button",
                class: "mini",
                role: "menuitemradio",
                "aria-checked": String(a.link === k),
                onclick: () => {
                  closeMenu();
                  relink(l, k);
                },
              },
              h("span", { class: `ld-sq${k === "none" ? " none" : ""}${k === "desk" ? " desk" : ""}`, style: k === "desk" ? "" : `background:${LINK_COLOR[k]}`, "aria-hidden": "true" }),
              k === "desk" ? "desk" : k === "none" ? "none" : k,
            ),
          )
        : []),
      h(
        "button",
        {
          type: "button",
          class: "mini",
          role: "menuitem",
          onclick: () => {
            closeMenu();
            openWindow(popHref(l), workspaceId);
          },
        },
        "Pop out",
      ),
      a.tabs.length < TABS_MAX
        ? h(
            "button",
            {
              type: "button",
              class: "mini",
              role: "menuitem",
              onclick: () => {
                closeMenu();
                openCatalog(a.id);
              },
            },
            "Add tab…",
          )
        : null,
      l.chart && !boxed()
        ? h(
            "button",
            {
              type: "button",
              class: "mini",
              role: "menuitem",
              onclick: async () => {
                closeMenu();
                const c = l.chart!;
                const cs = c.state();
                const why = await addPanelSplit(a.id, "chart", { symbol: c.symbol(), state: { range: cs.range, size: cs.size, type: cs.type, inds: cs.inds, ext: cs.ext } });
                if (why) say(why);
              },
            },
            "Stack chart",
          )
        : null,
      totalPanels(doc) > 1
        ? h(
            "button",
            {
              type: "button",
              class: "mini",
              role: "menuitem",
              onclick: () => {
                closeMenu();
                void closeTab(l, a.active);
              },
            },
            a.tabs.length > 1 ? "Close tab" : "Close panel",
          )
        : null,
    );
    box.addEventListener("keydown", (e) => e.key === "Escape" && closeMenu());
    at.after(box);
    placeUnder(box, at);
    menuOpen = box;
  }

  function hasPanel(t: PanelType): { area: Area; tabIndex: number } | null {
    for (const a of doc.areas) {
      reconcileArea(a);
      const ti = a.tabs.findIndex((tb) => tb.panel === t);
      if (ti >= 0) return { area: a, tabIndex: ti };
    }
    return null;
  }

  interface AreaSnapshot {
    col: number;
    row: number;
    colSpan: number;
    rowSpan: number;
    tabs: AreaTab[];
    active: number;
    panel: PanelType;
    link: AreaLink;
    state: Record<string, unknown>;
  }

  function snapshotArea(a: Area): AreaSnapshot {
    reconcileArea(a);
    const tabs = a.tabs.map((tb) => ({
      id: tb.id,
      panel: tb.panel,
      link: tb.link,
      state: JSON.parse(JSON.stringify(tb.state ?? {})) as Record<string, unknown>,
    }));
    const active = a.active;
    const cur = tabs[active];
    return {
      col: a.col,
      row: a.row,
      colSpan: a.colSpan,
      rowSpan: a.rowSpan,
      tabs,
      active,
      panel: cur.panel,
      link: cur.link,
      state: cur.state,
    };
  }

  function restoreArea(a: Area, snap: AreaSnapshot) {
    const tabs = snap.tabs.map((tb) => ({
      id: tb.id,
      panel: tb.panel,
      link: tb.link,
      state: JSON.parse(JSON.stringify(tb.state ?? {})) as Record<string, unknown>,
    }));
    const active = Math.max(0, Math.min(tabs.length - 1, snap.active));
    const cur = tabs[active];
    a.col = snap.col;
    a.row = snap.row;
    a.colSpan = snap.colSpan;
    a.rowSpan = snap.rowSpan;
    a.tabs = tabs;
    a.active = active;
    a.panel = cur.panel;
    a.link = cur.link;
    a.state = cur.state;
    reconcileArea(a);
  }

  type MountResult = { ok: true; live: Live; committedAt: number } | { ok: false; reason: string; timedOut?: boolean };

  async function mountAreaActive(
    l: Live,
    fresh: boolean,
    guardOrderBox = false,
    deadlineAt?: number,
    onDeadlineAbort?: () => void,
  ): Promise<MountResult> {
    const a = l.area;
    if (deadlineAt !== undefined && Date.now() >= deadlineAt) {
      onDeadlineAbort?.();
      return { ok: false, reason: "Dock back timed out.", timedOut: true };
    }
    let timedOut = false;
    let timer: ReturnType<typeof setTimeout> | null = null;
    const makePromise = make(a, 0, fresh, false);
    let made: Live;
    if (deadlineAt !== undefined) {
      const waitMs = Math.max(0, deadlineAt - Date.now());
      const race = await Promise.race([
        makePromise.then((lv) => ({ kind: "made" as const, lv })),
        new Promise<{ kind: "timeout" }>((resolve) => {
          timer = setTimeout(() => {
            timedOut = true;
            onDeadlineAbort?.();
            resolve({ kind: "timeout" });
          }, waitMs);
        }),
      ]);
      if (timer !== null) clearTimeout(timer);
      if (race.kind === "timeout") {
        void makePromise.then(
          (late) => late.stop(),
          () => {},
        );
        return { ok: false, reason: "Dock back timed out.", timedOut: true };
      }
      made = race.lv;
    } else {
      made = await makePromise;
    }
    const commitTs = Date.now();
    if (timedOut || (deadlineAt !== undefined && commitTs >= deadlineAt)) {
      made.stop();
      onDeadlineAbort?.();
      return { ok: false, reason: "Dock back timed out.", timedOut: true };
    }
    if (!root.isConnected || !lives.includes(l) || !l.el.isConnected) {
      made.stop();
      return { ok: false, reason: "Workspace changed before the panel could mount." };
    }
    if (guardOrderBox && openBox()) {
      made.stop();
      return { ok: false, reason: BOX_BUSY };
    }
    l.stop();
    lives[lives.indexOf(l)] = made;
    renumber();
    l.el.replaceWith(made.el);
    if (!made.el.isConnected) {
      made.stop();
      return { ok: false, reason: "Panel could not be mounted in workspace." };
    }
    dress(made);
    refreshChartHeadings();
    if (lastDesk) made.setDesk?.(lastDesk);
    void made.ready;
    if (made.chart) {
      const wantSym = a.link === "desk" ? symbol : ((activeTabOf(a).state.symbol as string) ?? symbol);
      void made.chart.show(wantSym);
    }
    return { ok: true, live: made, committedAt: commitTs };
  }

  function pauseAreaActive(l: Live, brokerName: string): Live | null {
    if (!lives.includes(l)) return null;
    const pausedLive = makePaused(l.area, 0, brokerName, false);
    l.stop();
    lives[lives.indexOf(l)] = pausedLive;
    renumber();
    l.el.replaceWith(pausedLive.el);
    dress(pausedLive);
    refreshChartHeadings();
    return pausedLive;
  }

  async function switchTab(l: Live, nextIdx: number) {
    const a = l.area;
    reconcileArea(a);
    if (nextIdx === a.active || nextIdx < 0 || nextIdx >= a.tabs.length) return;
    if (l.chart?.boxOpen()) return say("An order box is open on this chart: close it first.");
    const nextTab = a.tabs[nextIdx];
    const refusal = validateNextActivePanels(
      [
        ...activePanelsForBudget().filter((x) => x.areaId !== a.id),
        specForCandidate(a.id, nextTab.panel, nextTab.link, nextTab.state),
      ],
      [a.id],
    );
    if (refusal) return say(refusal.reason);
    const cur = activeTabOf(a);
    cur.state = cleanState(cur.panel, l.state());
    a.state = cur.state;
    const prevSnap = snapshotArea(a);
    a.active = nextIdx;
    reconcileArea(a);
    const mounted = await mountAreaActive(l, false);
    if (!mounted.ok) {
      restoreArea(a, prevSnap);
      return;
    }
    writeState(a, activeTabOf(a).state);
    restyle();
    paintControl();
  }

  async function addTab(
    l: Live,
    panel: PanelType,
    opts: { link?: AreaLink; state?: Record<string, unknown>; quiet?: boolean; deadlineAt?: number } = {},
  ): Promise<MountResult> {
    const fail = (reason: string, timedOut = false): MountResult => {
      if (!opts.quiet) say(reason);
      return timedOut ? { ok: false, reason, timedOut: true } : { ok: false, reason };
    };
    if (opts.deadlineAt !== undefined && Date.now() >= opts.deadlineAt) return fail("Dock back timed out.", true);
    if (openBox()) return fail(BOX_BUSY);
    if (!root.isConnected || !lives.includes(l)) return fail("Target area is not mounted in workspace.");
    const a = l.area;
    reconcileArea(a);
    if (a.tabs.length >= TABS_MAX) return fail(`At most ${TABS_MAX} tabs in one area.`);
    if (totalPanels(doc) >= PANELS_MAX) return fail(`At most ${PANELS_MAX} panels in one layout.`);
    if (!REGISTRY[panel].many && hasPanel(panel)) return fail(`${REGISTRY[panel].name} is on this layout already.`);
    if (isLocked()) return fail(LOCKED_WORDS);
    const linkToUse: AreaLink = opts.link ?? (REGISTRY[panel].linked ? a.link : "desk");
    const candState = cleanState(panel, opts.state ?? {});
    const bWhy = budgetProblemFor(panel, opts.state ?? { symbol }, a.id, linkToUse);
    if (bWhy) return fail(bWhy);
    const cur = activeTabOf(a);
    cur.state = cleanState(cur.panel, l.state());
    a.state = cur.state;
    const prevSnap = snapshotArea(a);
    let rolledBack = false;
    const rollback = () => {
      if (rolledBack) return;
      rolledBack = true;
      restoreArea(a, prevSnap);
    };
    a.tabs.push({ id: nextTabId(a), panel, link: linkToUse, state: candState });
    a.active = a.tabs.length - 1;
    reconcileArea(a);
    const mounted = await mountAreaActive(l, opts.state === undefined, true, opts.deadlineAt, rollback);
    if (!mounted.ok || !lives.includes(mounted.live) || !mounted.live.el.isConnected) {
      rollback();
      return fail(mounted.ok ? "Panel could not be mounted in workspace." : mounted.reason, !mounted.ok && Boolean(mounted.timedOut));
    }
    leavePlain();
    writeState(a, activeTabOf(a).state);
    changed();
    return mounted;
  }

  async function closeTab(l: Live, tabIdx: number) {
    if (openBox()) return say(BOX_BUSY);
    if (isLocked()) return say(LOCKED_WORDS);
    if (totalPanels(doc) <= 1) return say("Cannot close the last panel in the workspace.");
    const a = l.area;
    reconcileArea(a);
    if (tabIdx < 0 || tabIdx >= a.tabs.length) return;
    if (a.tabs.length > 1) {
      if (tabIdx === a.active) {
        a.tabs.splice(tabIdx, 1);
        a.active = Math.min(tabIdx, a.tabs.length - 1);
        reconcileArea(a);
        const exposed = activeTabOf(a);
        const refusal = validateNextActivePanels(
          [
            ...activePanelsForBudget().filter((x) => x.areaId !== a.id),
            specForCandidate(a.id, exposed.panel, exposed.link, exposed.state),
          ],
          [a.id],
        );
        if (refusal) {
          const paused = pauseAreaActive(l, refusal.broker);
          if (!paused) return;
          writeState(a, exposed.state);
          changed();
          return;
        }
        const mounted = await mountAreaActive(l, false, true);
        if (!mounted.ok) return;
        writeState(a, activeTabOf(a).state);
      } else {
        const cur = activeTabOf(a);
        cur.state = cleanState(cur.panel, l.state());
        a.tabs.splice(tabIdx, 1);
        if (tabIdx < a.active) a.active--;
        reconcileArea(a);
        paintTabs(l);
        writeState(a, l.state());
      }
      changed();
      return;
    }
    const removedId = a.id;
    const before = boxed() ? placed() : null;
    undos = [];
    if (!removeAreaFromDoc(doc, removedId)) return say("Cannot close the last panel in the workspace.");
    if (maximizedAreaId === removedId) maximizedAreaId = null;
    l.stop();
    lives.splice(lives.indexOf(l), 1);
    l.el.remove();
    if (before) {
      delete before[removedId];
      boxShares = toShares(before, roomNow());
    }
    write({ [removedId]: null });
    renumber();
    refreshChartHeadings();
    changed();
  }

  function relink(l: Live, k: AreaLink) {
    if (openBox()) return say(BOX_BUSY);
    if (isLocked()) return say(LOCKED_WORDS);
    const tab = activeTabOf(l.area);
    tab.link = k;
    l.area.link = k;
    paintSq(l);
    paintTabs(l);
    changed();
  }

  async function showHere(l: Live, t: PanelType) {
    if (openBox()) return say(BOX_BUSY);
    if (isLocked()) return say(LOCKED_WORDS);
    const a = l.area;
    if (totalPanels(doc) > PANELS_MAX) return say(`At most ${PANELS_MAX} panels in one layout.`);
    const found = !REGISTRY[t].many ? hasPanel(t) : null;
    if (found) {
      if (found.area === a) {
        await switchTab(l, found.tabIndex);
        return;
      }
      const o = found.area;
      if (o.tabs.length === 1 && a.tabs.length === 1) {
        const keep = { col: a.col, row: a.row, colSpan: a.colSpan, rowSpan: a.rowSpan };
        Object.assign(a, { col: o.col, row: o.row, colSpan: o.colSpan, rowSpan: o.rowSpan });
        Object.assign(o, keep);
        changed();
        return;
      }
      const otherLive = lives.find((x) => x.area === o);
      if (otherLive) {
        const curAState = cleanState(activeTabOf(a).panel, l.state());
        const oldATab: AreaTab = { ...a.tabs[a.active], state: curAState };
        const foundState = found.tabIndex === o.active ? cleanState(o.tabs[found.tabIndex].panel, otherLive.state()) : o.tabs[found.tabIndex].state;
        const foundTab: AreaTab = { ...o.tabs[found.tabIndex], state: foundState };
        const nextActive = [
          ...activePanelsForBudget().filter((x) => x.areaId !== a.id && (found.tabIndex === o.active ? x.areaId !== o.id : true)),
          specForCandidate(a.id, foundTab.panel, foundTab.link, foundTab.state),
          ...(found.tabIndex === o.active ? [specForCandidate(o.id, oldATab.panel, oldATab.link, oldATab.state)] : []),
        ];
        const swapRefusal = validateNextActivePanels(nextActive, found.tabIndex === o.active ? [a.id, o.id] : [a.id]);
        if (swapRefusal) return say(swapRefusal.reason);

        const curA = activeTabOf(a);
        curA.state = curAState;
        a.state = curAState;
        if (found.tabIndex === o.active) {
          o.tabs[found.tabIndex].state = foundState;
          o.state = foundState;
        }
        const snapA = snapshotArea(a);
        const snapO = snapshotArea(o);
        const tmp = a.tabs[a.active];
        a.tabs[a.active] = o.tabs[found.tabIndex];
        o.tabs[found.tabIndex] = tmp;
        reconcileArea(a);
        reconcileArea(o);
        const resA = await mountAreaActive(l, false, true);
        if (!resA.ok) {
          restoreArea(a, snapA);
          restoreArea(o, snapO);
          return say(resA.reason);
        }
        if (found.tabIndex === o.active) {
          const resO = await mountAreaActive(otherLive, false, true);
          if (!resO.ok) return say(resO.reason);
        } else paintTabs(otherLive);
        changed();
      }
      return;
    }
    const nextLink: AreaLink = REGISTRY[t].linked ? a.link : "desk";
    const bWhy = budgetProblemFor(t, { symbol }, a.id, nextLink);
    if (bWhy) return say(bWhy);
    const nextTabs = [...a.tabs];
    nextTabs[a.active] = { id: nextTabs[a.active]?.id ?? "t1", panel: t, link: nextLink, state: {} };
    const na: Area = syncArea({ id: a.id, col: a.col, row: a.row, colSpan: a.colSpan, rowSpan: a.rowSpan, tabs: nextTabs, active: a.active });
    write({ [a.id]: null });
    const made = await make(na, 0, true);
    if (openBox() || !lives.includes(l)) {
      made.stop();
      return say(REBUILD_WAITS_NOW);
    }
    doc.areas[doc.areas.indexOf(a)] = na;
    l.stop();
    lives[lives.indexOf(l)] = made;
    renumber();
    l.el.replaceWith(made.el);
    dress(made);
    if (lastDesk) made.setDesk?.(lastDesk);
    void made.ready;
    if (made.chart) void made.chart.show(symbol);
    changed();
  }

  function renumber() {
    let k = 0;
    for (const l of lives) l.n = l.area.panel === "chart" ? ++k : 0;
  }

  function restyle() {
    grid.classList.toggle("ws-boxed", boxed());
    if (boxed()) {
      grid.classList.add("ws-lay");
      grid.classList.remove("ws-asis");
      grid.classList.toggle("ws-locked", isLocked());
      control.classList.toggle("ws-locked", isLocked());
      paintMaximize();
      return fitBoxes();
    }
    const plain = name === "DESK" && sameSizes(doc, design) && plainDeskLayout();
    grid.classList.toggle("ws-lay", !plain);
    grid.classList.toggle("ws-asis", calm() && doc.cols.join() === design.cols.join());
    grid.classList.toggle("ws-locked", isLocked());
    control.classList.toggle("ws-locked", isLocked());
    const open = openBox();
    sheet.textContent = plain ? "" : gridCss(doc, open ? open.area : null, fitWindow() ? FIT_FROM : undefined);
    paintMaximize();
    placeHandles();
  }

  function changed() {
    closeMenu();
    keepBoxed(true);
    restyle();
    paintControl();
  }

  function showBoxes(b: Boxes) {
    boxNow = b;
    sheet.textContent = boxCss(b, fitWindow() ? FIT_FROM : 1100, maximizedAreaId, openBox()?.area.id ?? null);
  }
  function fitBoxes() {
    showBoxes(placed());
    placeHandles();
  }
  /** Follows the pointer until it is let go; Escape puts it back. */
  function follow(onMove: (dx: number, dy: number, at: PointerEvent) => void, onEnd: (ok: boolean) => void, from: PointerEvent) {
    cancelDragNow?.();
    const [x, y, sx, sy] = [from.clientX, from.clientY, grid.scrollLeft, grid.scrollTop];
    const move = (m: PointerEvent) => onMove(m.clientX - x + grid.scrollLeft - sx, m.clientY - y + grid.scrollTop - sy, m);
    const end = (ok: boolean) => {
      cancelDragNow = null;
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", up);
      window.removeEventListener("pointercancel", off);
      window.removeEventListener("keydown", esc, true);
      onEnd(ok);
    };
    const up = () => end(true);
    const off = () => end(false);
    const esc = (k: KeyboardEvent) => {
      if (k.key !== "Escape") return;
      k.preventDefault();
      k.stopPropagation();
      end(false);
    };
    cancelDragNow = off;
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", up);
    window.addEventListener("pointercancel", off);
    window.addEventListener("keydown", esc, true);
  }
  const boxesHeld = (): boolean => {
    if (openBox()) say(BOX_BUSY);
    else if (isLocked()) say(LOCKED_WORDS);
    else return maximizedAreaId !== null || !desktopOk();
    return true;
  };
  function boxesDone(start: Boxes, ok: boolean) {
    if (ok) {
      const was = boxShares;
      undos = [...undos.slice(-19), () => ((boxShares = was), keepBoxed(true), restyle())];
      boxShares = toShares(boxNow, roomNow());
    } else boxNow = start;
    if (ok) keepBoxed(true);
    restyle();
  }
  function sizeBox(e: PointerEvent, id: string, edge: "r" | "b" | "c") {
    if (e.button || boxesHeld()) return;
    e.preventDefault();
    const start = boxNow;
    let moved = false;
    follow(
      (dx, dy) => {
        moved ||= Math.abs(dx) + Math.abs(dy) > 2;
        if (moved) showBoxes(grow(start, doc, id, edge === "b" ? 0 : dx, edge === "r" ? 0 : dy, together, roomNow()));
      },
      (ok) => boxesDone(start, ok && moved),
      e,
    );
  }
  /** By its head: a stock's boxes together, or one alone when they are set to move apart. */
  function moveBox(e: PointerEvent, l: Live) {
    if (e.button || boxesHeld()) return;
    const start = boxNow;
    const ids = together(l.area.id);
    const els = lives.filter((x) => ids.includes(x.area.id)).map((x) => x.el);
    let went: { dx: number; dy: number; at: PointerEvent } | null = null;
    follow(
      (dx, dy, at) => {
        if (!went && Math.abs(dx) + Math.abs(dy) < 6) return;
        if (!went) {
          grid.classList.add("ws-moving");
          for (const el of els) el.classList.add("ws-moved");
        }
        went = { dx, dy, at };
        showBoxes({ ...start, ...Object.fromEntries(ids.map((i) => [i, { ...start[i], x: start[i].x + dx, y: start[i].y + dy }])) });
      },
      (ok) => {
        grid.classList.remove("ws-moving");
        for (const el of els) el.classList.remove("ws-moved");
        if (ok && went) {
          const r = grid.getBoundingClientRect();
          boxNow = drop(start, doc, ids, went.dx, went.dy, { x: went.at.clientX - r.left + grid.scrollLeft, y: went.at.clientY - r.top + grid.scrollTop }, together, roomNow());
        }
        boxesDone(start, ok && went !== null);
      },
      e,
    );
  }
  function boxHandles() {
    if (openBox() || !desktopOk()) return;
    for (const [id, b] of Object.entries(boxNow))
      for (const edge of ["r", "b", "c"] as const) {
        const hd = h("div", { class: `ws-h ws-bx ws-bx-${edge}`, "data-box": id });
        hd.style.left = `${edge === "b" ? b.x : b.x + b.w - (edge === "c" ? 10 : 2)}px`;
        hd.style.top = `${edge === "r" ? b.y : b.y + b.h - (edge === "c" ? 10 : 2)}px`;
        if (edge === "r") hd.style.height = `${b.h - 10}px`;
        if (edge === "b") hd.style.width = `${b.w - 10}px`;
        hd.addEventListener("pointerdown", (e) => sizeBox(e as PointerEvent, id, edge));
        handles.append(hd);
      }
  }

  const handles = h("div", { class: "ws-handles", "aria-hidden": "true" });
  function trackPx(list: string, n: number, total: number): number[] {
    const px = list
      .split(/\s+/)
      .map(Number.parseFloat)
      .filter((x) => Number.isFinite(x));
    if (px.length === n) return px;
    return Array(n).fill(total / n);
  }
  function trackStarts(px: number[], gap: number): number[] {
    const out: number[] = [];
    let at = 0;
    for (let i = 0; i < px.length; i++) {
      out.push(at);
      at += px[i] + gap;
    }
    return out;
  }
  /** The strips follow the grid when it gets another size, as beside an opened panel. */
  const sized = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(() => refit());
  const refit = () => (!boxed() ? placeHandles() : cancelDragNow ? undefined : fitBoxes());
  const watchGrid = () => {
    sized?.disconnect();
    sized?.observe(grid);
  };
  function placeHandles() {
    clear(handles);
    if (maximizedAreaId !== null) return;
    if (boxed()) return boxHandles();
    const cs = getComputedStyle(grid);
    const r = grid.getBoundingClientRect();
    const colGap = Number.parseFloat(cs.columnGap) || 4;
    const rowGap = Number.parseFloat(cs.rowGap) || colGap;
    const colPx = trackPx(cs.gridTemplateColumns, doc.cols.length, r.width);
    const rowPx = trackPx(cs.gridTemplateRows, doc.rows.length, r.height);
    const colStarts = trackStarts(colPx, colGap);
    const rowStarts = trackStarts(rowPx, rowGap);
    const hasCross = (px: number[]) => px.some((x) => x > 0);
    for (const axis of ["col", "row"] as const) {
      const mainPx = axis === "col" ? colPx : rowPx;
      const mainStarts = axis === "col" ? colStarts : rowStarts;
      const mainGap = axis === "col" ? colGap : rowGap;
      const crossPx = axis === "col" ? rowPx : colPx;
      const crossStarts = axis === "col" ? rowStarts : colStarts;
      const crossN = crossPx.length;
      const n = mainPx.length;
      for (let i = 0; i < n - 1; i++) {
        const t1 = i + 1;
        const t2 = i + 2;
        const segs: [number, number][] = [];
        let segStart = -1;
        for (let k = 0; k < crossN; k++) {
          const c = k + 1;
          const spanned =
            axis === "row"
              ? doc.areas.some((a) => a.col <= c && c < a.col + a.colSpan && a.row <= t1 && t2 < a.row + a.rowSpan)
              : doc.areas.some((a) => a.row <= c && c < a.row + a.rowSpan && a.col <= t1 && t2 < a.col + a.colSpan);
          if (!spanned) {
            if (segStart === -1) segStart = k;
          } else if (segStart !== -1) {
            segs.push([segStart, k - 1]);
            segStart = -1;
          }
        }
        if (segStart !== -1) segs.push([segStart, crossN - 1]);
        for (const [startIdx, endIdx] of segs) {
          const hd = h("div", { class: `ws-h ws-h-${axis}`, title: "Drag to resize; a double click puts it back" });
          const wide = Math.max(8, mainGap);
          hd.style[axis === "col" ? "left" : "top"] = `${mainStarts[i] + mainPx[i] + mainGap / 2 - wide / 2}px`;
          hd.style[axis === "col" ? "width" : "height"] = `${wide}px`;
          if (hasCross(crossPx)) {
            const s0 = crossStarts[startIdx];
            const s1 = crossStarts[endIdx] + crossPx[endIdx];
            if (axis === "row") {
              hd.style.left = `${s0}px`;
              hd.style.width = `${Math.max(0, s1 - s0)}px`;
              hd.style.right = "auto";
            } else {
              hd.style.top = `${s0}px`;
              hd.style.height = `${Math.max(0, s1 - s0)}px`;
              hd.style.bottom = "auto";
            }
          }
          hd.addEventListener("pointerdown", (e) => drag(e as PointerEvent, axis, i));
          hd.addEventListener("dblclick", () => putBack(axis, i));
          handles.append(hd);
        }
      }
    }
  }
  function drag(e: PointerEvent, axis: "col" | "row", i: number) {
    if (openBox()) return say(BOX_BUSY);
    if (isLocked()) return say(LOCKED_WORDS);
    e.preventDefault();
    const cs = getComputedStyle(grid);
    const r = grid.getBoundingClientRect();
    const tracks = axis === "col" ? [...doc.cols] : [...doc.rows];
    const px = trackPx(axis === "col" ? cs.gridTemplateColumns : cs.gridTemplateRows, tracks.length, axis === "col" ? r.width : r.height);
    const mins = trackMins(doc, axis);
    const from = axis === "col" ? e.clientX : e.clientY;
    let moved = false;
    const move = (m: PointerEvent) => {
      const by = (axis === "col" ? m.clientX : m.clientY) - from;
      if (!by && !moved) return;
      moved = true;
      const next = resizeTracks(tracks, px, i, by, mins);
      if (axis === "col") doc.cols = next;
      else doc.rows = next;
      restyle();
    };
    const up = () => {
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", up);
      window.removeEventListener("pointercancel", up);
      // A plain press leaves the strips as they are: a double click needs the same one twice.
      if (!moved) return;
      sizesNow();
      changed();
    };
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", up);
    window.addEventListener("pointercancel", up);
  }
  /** The sizes stay with the layout, unless its panels were changed too: then they are part of that change. */
  function sizesNow(of: LayoutDoc = doc) {
    if (structureOfNoLock(unsized(doc)) !== structureOfNoLock(unsized(design))) return;
    keepSizes(sizesOf(), design, of);
    base = { ...base, cols: [...of.cols], rows: [...of.rows] };
  }
  function putBack(axis: "col" | "row", i: number) {
    if (openBox()) return say(BOX_BUSY);
    if (isLocked()) return say(LOCKED_WORDS);
    const from = axis === "col" ? design.cols : design.rows;
    const to = axis === "col" ? doc.cols : doc.rows;
    if (from.length !== to.length) return;
    to[i] = from[i];
    to[i + 1] = from[i + 1];
    sizesNow();
    changed();
  }

  async function render(fromUrl = true): Promise<boolean> {
    if (openBox()) return false;
    cancelDragNow?.();
    closeMenu();
    const built = await buildLayoutLives(fromUrl);
    if (openBox()) {
      for (const l of built) l.stop();
      later = async () => void ((await render()) && showCharts());
      say(REBUILD_WAITS_NOW);
      return false;
    }
    for (const l of lives) l.stop();
    lives = built;
    grid = h("div", { class: "ws-grid" }, ...lives.map((l) => l.el), handles);
    watchGrid();
    lives.forEach(dress);
    lay();
    restyle();
    if (lastDesk) for (const l of lives) l.setDesk?.(lastDesk);
    paintControl();
    return true;
  }

  function showCharts() {
    for (const l of lives) {
      if (!l.chart) continue;
      const lockedSym = panelSymLock(l);
      void l.chart.show(lockedSym ?? (l.area.link === "desk" ? symbol : l.chart.symbol()));
    }
  }

  function resolve(asked: string | null): boolean {
    if (!asked) return true;
    const builtIn = builtInNamed(saved, asked);
    if (builtIn) {
      name = builtIn;
      own = false;
      design = BUILT_INS[builtIn];
      base = withSizes(sizesOf(), design);
      doc = copyDoc(base);
      takeKept();
      return true;
    }
    const s = saved.find((x) => x.name.toLowerCase() === asked.toLowerCase());
    if (!s) return false;
    if (!s.doc) {
      say(`${UNREAD_WORDS} (${s.name}: ${s.why}).`);
      return true;
    }
    name = s.name;
    own = true;
    design = s.doc;
    base = withSizes(sizesOf(), design);
    doc = copyDoc(base);
    return true;
  }

  async function readList(): Promise<boolean> {
    const r = await get("/api/layouts");
    if (errorOf(r)) {
      listOk = false;
      return false;
    }
    const rows = r.data?.layouts ?? [];
    saved = savedOf(rows);
    marks = marksOf(r.data?.marks) ?? { starred: [], hidden: [] };
    listOk = true;
    cacheLayouts(rows, marks);
    const mine = saved.find((x) => x.name.toLowerCase() === name.toLowerCase());
    // The address named the saved one: the built-in of that name showed only until the first list came.
    if (!listed && !own && mine?.doc && !dirty() && params().get("layout")?.toLowerCase() === name.toLowerCase()) waitingFor = name;
    listed = true;
    if (waitingFor) {
      const w = waitingFor;
      if (saved.some((x) => x.name.toLowerCase() === w.toLowerCase())) {
        if (openBox()) wait(async () => void (await readList()));
        else {
          waitingFor = null;
          say("");
          resolve(w);
          if (await render()) showCharts();
        }
      }
    } else if (own && mine?.doc && !dirty() && JSON.stringify(mine.doc) !== JSON.stringify(design)) {
      if (openBox()) wait(async () => void (await readList()));
      else {
        design = mine.doc;
        base = withSizes(sizesOf(), design);
        doc = copyDoc(base);
        if (await render()) showCharts();
      }
    }
    paintControl();
    return true;
  }

  const lib = layoutControl({
    control,
    said,
    current: () => ({ name, dirty: dirty(), builtIn: !own, resized: withSizes(sizesOf(), design) !== design }),
    list: () => ({ saved, marks, ok: listOk }),
    boxOpen: () => openBox() !== null,
    use: (n) => useLayout(n),
    docOf: (n) => docOf(n),
    snapshot: () => snapshot(),
    savedAs: async (n, posted) => {
      const r = posted ? readLayout(posted) : null;
      if (r?.ok) {
        name = n;
        own = true;
        design = base = r.doc;
        sizesNow();
        forceDirty = false;
        if (base.locked) doc.locked = true;
        else delete doc.locked;
        doc.areas.forEach((a, i) => {
          a.tabs = JSON.parse(JSON.stringify(base.areas[i].tabs));
          reconcileArea(a);
        });
        write({ layout: name, range: null, size: null, type: null, ind: null, ext: null, src: null, cs: null, list: null, filter: null, nsym: null });
        for (const l of lives) writeState(l.area, activeTabOf(l.area).state);
        restyle();
      }
      await readList();
    },
    renamed: async (from, to) => {
      await readList();
      if (from.toLowerCase() === name.toLowerCase()) {
        name = to;
        sizesNow();
        write({ layout: to });
      }
      paintControl();
    },
    deleted: async (n) => {
      await readList();
      let more: string | undefined;
      if (n.toLowerCase() === name.toLowerCase()) {
        if (openBox()) {
          later = async () => void (await useLayout(HOME));
          more = REBUILD_WAITS;
        } else await useLayout(HOME);
      }
      paintControl();
      return more;
    },
    reset: async () => {
      if (openBox()) return void say(BOX_BUSY);
      forceDirty = false;
      maximizedAreaId = null;
      keepSizes(sizesOf(), design, design);
      base = { ...base, cols: design.cols, rows: design.rows };
      doc = copyDoc(base);
      clearAreaParams();
      if (await render()) showCharts();
    },
    reread: () => readList(),
    setMarks: (m) => {
      marks = m;
      paintControl();
    },
    addPanel: () => openCatalog(),
    extras: extrasEl,
  });
  const paintGridControls = () => {
    const activeGrid = detectChartGrid(doc);
    const activePreset = CHART_GRID_PRESETS.find(([id]) => id === activeGrid);
    gridBtn.textContent = activePreset ? `${activePreset[1]} ▾` : "GRID ▾";
    syncBtn.setAttribute("aria-pressed", String(gridSync));
    clear(
      gridPop,
      ...CHART_GRID_PRESETS.map(([id, label]) =>
        h(
          "button",
          {
            type: "button",
            role: "menuitemradio",
            "aria-checked": String(activeGrid === id),
            onclick: () => void applyChartGrid(id),
          },
          `${activeGrid === id ? "✓ " : "  "}${label}`,
        ),
      ),
    );
  };
  gridBtn.addEventListener("click", (e) => {
    e.stopPropagation();
    const open = gridPop.hidden;
    if (open) paintGridControls();
    gridPop.hidden = !open;
    const at = gridBtn.getBoundingClientRect();
    Object.assign(gridPop.style, { left: `${at.left}px`, top: `${at.bottom}px` });
    gridBtn.setAttribute("aria-expanded", String(open));
  });
  async function applyChartGrid(id: ChartGridId) {
    if (openBox()) return say(BOX_BUSY);
    if (isLocked()) return say(LOCKED_WORDS);
    gridPop.hidden = true;
    gridBtn.setAttribute("aria-expanded", "false");
    doc = copyDoc(buildChartGridDoc(id, gridSync));
    forceDirty = true;
    maximizedAreaId = null;
    clearAreaParams();
    if (await render()) showCharts();
    paintControl();
  }
  async function toggleGridSync() {
    if (openBox()) return say(BOX_BUSY);
    if (isLocked()) return say(LOCKED_WORDS);
    gridSync = !gridSync;
    let idx = 0;
    for (const a of doc.areas) {
      reconcileArea(a);
      const tab = activeTabOf(a);
      if (tab.panel === "chart") {
        const nextLink = gridLinkForIndex(idx++, gridSync);
        tab.link = nextLink;
        a.link = nextLink;
      }
    }
    forceDirty = true;
    if (await render()) showCharts();
    paintControl();
  }
  const paintControl = () => {
    paintGridControls();
    // These set the panels in rows and columns, which boxes have none of.
    if (boxed()) gridWrap.hidden = syncBtn.hidden = true;
    paintLock();
    paintBudget();
    pollRef?.repaintAlerts?.();
    lib.paint();
  };

  function docOf(n: string): LayoutDoc | null {
    const b = builtInNamed(saved, n);
    if (b) return BUILT_INS[b];
    return saved.find((x) => x.name.toLowerCase() === n.toLowerCase())?.doc ?? null;
  }

  function snapshot(): LayoutDoc {
    const d = copyDoc(doc);
    for (const a of d.areas) {
      reconcileArea(a);
      const l = lives.find((x) => x.area.id === a.id);
      if (l) {
        const tab = activeTabOf(a);
        tab.state = cleanState(tab.panel, l.state());
        a.state = tab.state;
      }
    }
    return d;
  }

  function clearAreaParams() {
    const p = params();
    const gone: Record<string, null> = {};
    for (const k of p.keys()) if (/^a\d{1,2}$/.test(k) || k === "cs") gone[k] = null;
    write(gone);
  }

  async function useLayout(n: string): Promise<string | null> {
    if (openBox()) return BOX_BUSY;
    const d = docOf(n);
    if (!d) return `No layout named ${n}.`;
    later = null;
    const was = { name, own, design, base, doc, waitingFor, forceDirty, maximizedAreaId, boxShares, boxesApart, search: location.search };
    const builtIn = builtInNamed(saved, n);
    own = !builtIn;
    name = builtIn ?? saved.find((x) => x.name.toLowerCase() === n.toLowerCase())!.name;
    design = d;
    base = withSizes(sizesOf(), d);
    doc = copyDoc(base);
    takeKept();
    forceDirty = false;
    maximizedAreaId = null;
    waitingFor = null;
    say("");
    clearAreaParams();
    if (name === HOME && !own) write({ layout: null });
    else write({ layout: name, range: null, size: null, type: null, ind: null, ext: null, src: null, list: null, filter: null, nsym: null });
    if (!(await render())) {
      ({ name, own, design, base, doc, waitingFor, forceDirty, maximizedAreaId, boxShares, boxesApart } = was);
      if (root.isConnected) history.replaceState(history.state, "", location.pathname + was.search);
      restyle();
      paintControl();
      later = async () => void (await useLayout(n));
      return REBUILD_WAITS_NOW;
    }
    showCharts();
    return null;
  }

  const asked = q.get("layout");
  if (asked && !resolve(asked)) {
    if (await readList()) {
      if (!resolve(asked)) say(`${UNREAD_WORDS}: no saved layout named ${asked}.`);
    } else {
      waitingFor = asked;
      remark("layouts.read", `${UNREAD_WORDS}: the saved layouts could not be read. They are asked for again.`, { still: () => root.isConnected && waitingFor === asked });
    }
  }
  if (plainNamed() && localStorage.getItem(lockKey()) === "1" && !doc.locked) {
    doc.locked = true;
    base = { ...base, locked: true };
  }
  const deskAlertOpts = (): AlertNoteOpts => {
    const hasBotsOrBooks = doc.areas.some((a) => a.tabs.some((t) => t.panel === "bots" || t.panel === "books"));
    const usesIbkr =
      hasBotsOrBooks ||
      getActiveBroker() === "ibkr" ||
      lives.some((l) => !l.paused && l.chart?.state().source === "ibkr");
    return { bots: hasBotsOrBooks, ibkr: usesIbkr };
  };
  await Promise.all([readBudget(), readChartSources()]);
  lives = await buildLayoutLives(true);
  const poll = deskPoll(
    root,
    (d) => {
      lastDesk = d;
      for (const l of lives) l.setDesk?.(d);
      if (!listOk) void readList();
      void readBudget();
    },
    deskAlertOpts,
  );
  pollRef = poll;
  // The top bar has a place for the tools and for what is said. In a window of its own the link mark stands beside the name, the tools behind the head's "⋯".
  const bar = document.querySelector<HTMLElement>("header.top .head-slot");
  poll.head.append(said);
  if (bar) {
    clear(bar, poll.head);
    clear(document.querySelector<HTMLElement>("header.top .layout-slot")!, h("h3", {}, "Layout"), control, link.wrap, poll.fresh);
  } else {
    const winHead = openHead();
    const box = h("div", { class: "more-sec layout-slot" }, control, poll.fresh);
    (winHead?.link ?? box).append(link.wrap);
    if (winHead) winHead.more(box);
    else poll.head.append(fold([box], "Layout", () => oddWords([box])).el);
  }
  const lay = () => clear(root, bar ? null : poll.head, kept, sheet, grid);
  grid = h("div", { class: "ws-grid" }, ...lives.map((l) => l.el), handles);
  watchGrid();
  lives.forEach(dress);
  lay();
  restyle();
  paintControl();
  if (!listOk && !waitingFor) void readList();
  const onResize = () => {
    if (!root.isConnected) {
      stop();
      return;
    }
    refit();
  };
  const onVis = () => {
    if (!root.isConnected) {
      stop();
      return;
    }
    paintBudget();
    if (!document.hidden) {
      void readBudget();
    }
  };
  window.addEventListener("resize", onResize);
  document.addEventListener("visibilitychange", onVis);

  const onSymbol = (e: Event) => {
    if (!root.isConnected) {
      stop();
      return;
    }
    if (boxed() && name === DAY_TRADE) return toSet(lastSet, String((e as CustomEvent).detail).toUpperCase());
    pick(String((e as CustomEvent).detail).toUpperCase(), true);
  };
  window.addEventListener("station:symbol", onSymbol);
  const onSetStock = (e: Event) => {
    const d = (e as CustomEvent).detail;
    if (!root.isConnected) stop();
    else if (d?.link && symbolParam(d.symbol)) toSet(d.link, symbolParam(d.symbol)!);
  };
  window.addEventListener(SET_STOCK, onSetStock);
  const onNews = (e: Event) => {
    if (!root.isConnected) {
      stop();
      return;
    }
    const sym = (e as CustomEvent).detail ?? null;
    const nwLive = lives.find((l) => l.news);
    if (!nwLive?.news) return;
    e.preventDefault();
    if (nwLive.maxHidden) {
      activeTabOf(nwLive.area).state.symbol = sym;
      nwLive.area.state = activeTabOf(nwLive.area).state;
      nwLive.news.news.setSymbol(sym);
      return;
    }
    nwLive.news.news.setSymbol(sym);
  };
  window.addEventListener("station:news", onNews);
  const askj = () => lives.find((l) => l.askj)?.askj;
  const onClaude = (e: Event) => {
    if (!root.isConnected) {
      stop();
      return;
    }
    if (!askj()) return;
    e.preventDefault();
    askj()!.claude.ask(String((e as CustomEvent).detail ?? ""));
  };
  const onScan = (e: Event) => {
    if (!root.isConnected) {
      stop();
      return;
    }
    if (!askj()) return;
    e.preventDefault();
    askj()!.claude.scan((e as CustomEvent).detail ?? null);
  };
  window.addEventListener("station:claude", onClaude);
  window.addEventListener("station:scan", onScan);
  const onLayout = (e: Event) => {
    if (!root.isConnected) {
      stop();
      return;
    }
    const d = (e as CustomEvent).detail ?? {};
    const tell: (t: string) => void = typeof d.say === "function" ? d.say : () => {};
    if (!d.name) return tell(layoutWords());
    const found = findName(saved, String(d.name));
    if (!found) return tell(`No layout named ${d.name}.`);
    void useLayout(found).then((why) => tell(why ?? `Layout ${found}`));
  };
  window.addEventListener("station:layout", onLayout);
  const onBrokerBudget = () => {
    if (!root.isConnected) {
      stop();
      return;
    }
    paintBudget();
    poll.repaintAlerts?.();
  };
  window.addEventListener(BROKER_EVENT, onBrokerBudget);
  const onMaxEsc = (e: KeyboardEvent) => {
    if (!root.isConnected) {
      stop();
      return;
    }
    if (e.key !== "Escape" || maximizedAreaId === null || escForOther()) return;
    if (menuOpen || document.querySelector(".cat-back, .lib-back, .cs-back")) return;
    const target = lives.find((x) => x.area.id === maximizedAreaId);
    if (!target) {
      maximizedAreaId = null;
      restyle();
      return;
    }
    e.preventDefault();
    toggleMaximize(target);
  };
  window.addEventListener("keydown", onMaxEsc);

  const leave = setInterval(() => {
    if (typeof document === "undefined" || typeof window === "undefined") {
      stop();
      return;
    }
    if (!root.isConnected) stop();
  }, 1000);
  function stop() {
    clearInterval(leave);
    poll.stop();
    link.stop();
    offBus();
    offDock();
    cancelDragNow?.();
    closeMenu();
    catHandle?.close();
    lib.stop();
    if (typeof document !== "undefined") {
      document.removeEventListener("click", onDocClick);
      document.removeEventListener("visibilitychange", onVis);
    }
    if (typeof window !== "undefined") {
      window.removeEventListener("resize", onResize);
      sized?.disconnect();
      window.removeEventListener("keydown", onMaxEsc);
      window.removeEventListener("station:symbol", onSymbol);
      window.removeEventListener(SET_STOCK, onSetStock);
      window.removeEventListener("station:news", onNews);
      window.removeEventListener("station:claude", onClaude);
      window.removeEventListener("station:scan", onScan);
      window.removeEventListener("station:layout", onLayout);
      window.removeEventListener(BROKER_EVENT, onBrokerBudget);
    }
    for (const l of lives) l.stop();
  }

  await Promise.all([poll.ready, ...lives.map((l) => l.ready)]);
  showCharts();
}

export { modeWord };

const ORDER_AT = "desk.orderAt";

export function orderAt(): "ibkr" | "schwab" {
  return localStorage.getItem(ORDER_AT) === "schwab" ? "schwab" : "ibkr";
}

export function orderAtWords(at: "ibkr" | "schwab"): string {
  return at === "schwab" ? "Schwab (real money)" : "Interactive Brokers";
}

export function deskLine(onSchwab: boolean, at: "ibkr" | "schwab"): string {
  return onSchwab ? `Data: Schwab. Orders: asked at BUY or SELL (last: ${orderAtWords(at)}).` : "Data: Interactive Brokers. Orders: Interactive Brokers.";
}

export function orderChooser(side: "BUY" | "SELL", symbol: string, meMode: string | undefined, close: () => void, openBox?: () => void): HTMLElement {
  const last = orderAt();
  const pick = (at: "ibkr" | "schwab") => () => localStorage.setItem(ORDER_AT, at);
  const mode = modeWord(meMode);
  const ibkr = h(
    "a",
    {
      class: `button${last === "ibkr" ? " primary" : ""}`,
      "data-nav": "1",
      href: ticketPath({ side, symbol }),
      onclick: (e: Event) => {
        pick("ibkr")();
        if (!openBox) return;
        e.preventDefault();
        e.stopPropagation();
        close();
        openBox();
      },
    },
    `Interactive Brokers · your ticket (${mode})`,
  );
  const schwab = h("a", { class: "button real", "data-nav": "1", href: schwabTicketPath(side, symbol), onclick: pick("schwab") }, "SCHWAB · REAL MONEY");
  const box = h(
    "div",
    { class: "order-at", role: "dialog", "aria-label": `${side} ${symbol}: order at` },
    h("span", { class: "label" }, `${side} ${symbol} · Order at:`),
    ibkr,
    schwab,
    h("button", { type: "button", class: "quiet mini", "aria-label": "Close", onclick: close }, "×"),
  );
  box.addEventListener("keydown", (e) => {
    if (e.key === "Escape") close();
  });
  queueMicrotask(() => (last === "schwab" ? schwab : ibkr).focus());
  return box;
}
