import { askText } from "../asknow";
import "./daytrade.css";
import { get } from "../api";
import { h, clear, note, hint, fold } from "../ui";
import { bus, DAY_LINKS, lastLinkSymbol, openWindow, SET_STOCK, shareSymbol, windowMode } from "../windows";
import { listedPages, listAddon } from "../nav";
import { gateWhy, OFF_WORDS, tileHost } from "./host";
import { daytradeTile, checkTile, emptyTile, type Tile, type TileBalanceSnap, type TileKept } from "./tile";
import { onAccounts, type Acct } from "../money";
import { money } from "../fmt";
import { LEAVE, windowId, endTiles, orderNotice } from "../orderreq";
import {
  applyFloatStyle,
  autoChartH,
  chartBox,
  hitTestDrop,
  insideWindow,
  wireDockBottomResize,
  wireDockedDrag,
  wireDockedSplitter,
  paintTracks,
  wireDockedTileResize,
  wireFloatingDrag,
  wireFloatingResize,
  type DropHit,
} from "./layoutctl";
import {
  addAdjacentTicker,
  addDock,
  applyPodPreset,
  assignTileToDock,
  countFloating,
  defaultDockFloat,
  defaultPodFloat,
  defaultTileFloat,
  dockAllFloating,
  dockForTile,
  groupTilesTogether,
  loadDaytradePrefs,
  moveDock,
  moveTileOrder,
  orderedTileIndices,
  removeAdjacentTicker,
  removeDock,
  renameDock,
  reorderTile,
  resetDaytradePrefs,
  resizeDock,
  saveDaytradePrefs,
  setBigTile,
  setDockActiveTile,
  setDockFloat,
  setDockSide,
  setPodFloat,
  setTileFloat,
  setTileSize,
  setTracks,
  toggleDockCollapsed,
  toggleDockTile,
  TILE_MAX_CHART_H,
  swapDocks,
  swapTiles,
  type DaytradeChartH,
  type DaytradeCols,
  type DaytradeDock,
  type DaytradePrefs,
  type DockSide,
} from "./prefs";

/** The chart's height in the other tiles while one tile's chart is big, and the least a chart gives way to. */
const SMALL_CHART_H = 150;
/** A tile this wide has its order area beside its chart. */
const WIDE_TILE = 1000;
/** And this wide, the source and age of its bars beside the chart's own buttons. */
const MID_TILE = 590;
/** Beside a chart, the order area has this share of the tile, within these. */
const ORDER_W = { share: 0.37, least: 372, most: 460 };
/** Below the order's rows, for a position's own line. */
const POS_LINE_H = 36;
/** Under a whole tile, and under its last row in view. */
const TILE_FOOT = 10;
const ROW_FOOT = 4;
/** The bar under a chart, with its gaps. */
const CHART_BAR_H = 20;

export { windowId };

export const LAYOUTS = [1, 2, 4, 6, 8] as const;
export type Layout = (typeof LAYOUTS)[number];
export const KEPT = "daytrade.screen";
/** A pop-out window keeps its own layout, so the main window's is not written over. */
export const KEPT_POP = "daytrade.screen.pop";
const keptKey = () => (windowMode() ? KEPT_POP : KEPT);
export const BUS = "jz.daytrade";
export { OFF_WORDS };
const HELP =
  "Accounts: Alpaca and Webull, paper and LIVE; Schwab is not offered here yet (its own ticket is F3). Each tile trades through the ticket of the account it shows, with every check that ticket makes, and shows only that account's position and orders. BUY or SELL opens that ticket's Preview over the lower part of the tile's chart, or in a wide tile under the buttons; Clear or Esc ends it and nothing was sent; the line beside Send says exactly what Send sends, and nothing goes until you tap Send (Send · LIVE places the live order immediately after the checks, with no further confirmation). There is no order hotkey. Changing the account, symbol, size or type, or tapping Close, clears the Preview. A Preview holds its shares at the ticket until it is sent or ended: a new Preview, Clear, a change or closing the page asks the ticket to end it at once, and a release that is not confirmed is said. If an answer to Preview or Send is lost, cannot be read or is incomplete, there is no Send; for Send the order may be out: look at the orders before trying again; nothing is sent again by itself. An answer that comes back after anything in its tile changed, and every answer that is not clear, shows at the top of the page until you dismiss it. A tile acts only in an account read as on, with its positions fresh, in the last 25 seconds; while a same-account read is incomplete, stale, or failed, Send waits and the Preview stays held for a fresh read, whereas when signed out, a switch reads off, the account changes, or the tile leaves the page, what it holds is ended and nothing is sent. When an account cannot be read, or is off, its last pending orders stay in sight, with no Cancel here, and its ticket page (F3) is linked. A LIVE tile has a red frame. Limit prices follow the ask (BUY) and the bid (SELL) until you nudge or type them, and stay empty without a quote read in the last 6 seconds. With Risk $ set, the sized shares follow the price unless typed, and go when they can no longer be worked out; while a Preview is held they stay as previewed. ⤢ Big chart fills the window with one chart and makes the other tiles smaller; press it again for the usual size. Drag the bar under a chart to set its height. Drag a tile or a group by its title bar: onto another to change places, or onto empty space to float it; Dock all puts everything back. Layout and tiles are kept in this browser, the main window's and a pop-out's apart, and Risk $ per window; a kept size comes back only in the account it was set in; a tile kept on a LIVE account opens on it, red.";

export interface Kept {
  layout: Layout;
  tiles: TileKept[];
}

export function loadKept(key = KEPT): Kept {
  try {
    const v = JSON.parse(localStorage.getItem(key) ?? localStorage.getItem(KEPT) ?? "null");
    const layout: Layout = LAYOUTS.includes(v?.layout) ? v.layout : 4;
    const tiles: TileKept[] = Array.isArray(v?.tiles) ? v.tiles.slice(0, 8).map(checkTile) : [];
    while (tiles.length < 8) tiles.push(emptyTile());
    return { layout, tiles };
  } catch {
    return { layout: 4, tiles: Array.from({ length: 8 }, emptyTile) };
  }
}

function keep(k: Kept, key = KEPT) {
  try {
    localStorage.setItem(key, JSON.stringify(k));
  } catch {
    // kept in this browser only
  }
}

/** Writes one tile, or the layout, over what is kept now. */
function keepPart(key: string, change: (k: Kept) => void) {
  const now = loadKept(key);
  change(now);
  keep(now, key);
}

/** Puts a symbol in a tile, here or in an open day-trade window. */
export function sendToTile(symbol: string, tile: number) {
  if (tile < 0 || tile >= 8) return;
  keepPart(KEPT, (k) => (k.tiles[tile] = checkTile({ ...k.tiles[tile], symbol })));
  bus(BUS).post({ kind: "symbol", tile, symbol });
  const link = DAY_LINKS[tile];
  if (!link) return;
  shareSymbol(link, symbol);
  window.dispatchEvent(new CustomEvent(SET_STOCK, { detail: { link, symbol } }));
}

/** The scanner's "Send to tile", shown only while the day-trade screen is on. */
export function tileSend(symbol: string): HTMLElement | null {
  if (!listedPages().some((p) => p.path === "/daytrade")) return null;
  const said = h("span", { class: "small dim", "aria-live": "polite" });
  const sel = h(
    "select",
    { class: "dt-to", "aria-label": `Send ${symbol} to a day-trade tile` },
    h("option", { value: "" }, "Send to tile"),
    ...Array.from({ length: 3 }, (_, i) => h("option", { value: String(i + 1) }, `Tile ${i + 1}${lastLinkSymbol(DAY_LINKS[i]) ? ` (${lastLinkSymbol(DAY_LINKS[i])})` : ""}`)),
  ) as HTMLSelectElement;
  sel.addEventListener("change", () => {
    const n = Number(sel.value);
    sel.value = "";
    if (!(n >= 1)) return;
    sendToTile(symbol, n - 1);
    said.textContent = ` ${symbol} is in tile ${n}.`;
  });
  return h("span", {}, sel, said);
}

const REMADE = "The accounts' switches read otherwise now, so the tiles were made again: what was previewed is ended and was not sent. Preview again.";

/** The screen's switch, read for the page list: read as anything but on, what every tile holds ends too. */
export async function daytradeOn(): Promise<boolean> {
  const r = await get("/api/daytrade");
  const why = gateWhy(r);
  if (why !== null) endTiles(why);
  return why === null;
}

function offView(root: HTMLElement, words: string) {
  clear(root, note(words, "warn"), h("a", { class: "button", href: "/setup?tab=brokers", "data-nav": "1" }, "Setup"));
}

export async function daytradePage(root: HTMLElement) {
  const gate = await get("/api/daytrade");
  if (gate.status === 404) listAddon("/daytrade", false);
  const closed = gateWhy(gate);
  if (closed) return offView(root, closed);
  const key = keptKey();
  const win = windowId();
  const k = loadKept(key);
  let prefs: DaytradePrefs = loadDaytradePrefs();
  let customOpen = false;
  let tiles: Tile[] = [];
  let ended = false;
  const host = await tileHost({
    tiles: () => (ended ? [] : tiles),
    over: () => ended || !root.isConnected,
    shut: () => shut(),
    remake: () => {
      for (const [i, t] of tiles.entries()) {
        if (t.previewed()) orderNotice(`Tile ${i + 1} \u00b7 ${t.symbol()}:`, note(REMADE, "warn"));
        t.dispose("A Send was on its way when the tiles were made again: its answer shows here.");
        t.el.remove();
      }
      tiles = [];
      lay();
    },
  });
  const pageEl = h("div", { class: "dt-page" });
  const balanceBar = h("div", { class: "dt-balance-bar" });
  /** Every account's balance, one press away: a tile says the balance of its own account. */
  const balances = fold([balanceBar], "All balances", () => (balanceBar.querySelector(".is-stale") ? h("span", { class: "warn" }, "STALE") : null));
  balances.el.classList.add("dt-balances");
  balances.el.hidden = true;
  /** Says what the window is too low to show with a tile's chart at its least. */
  const fitNote = h("span", { class: "dt-fit-note", hidden: true });
  const sayFit = (words: string) => {
    fitNote.hidden = !words;
    if (fitNote.textContent !== words) fitNote.textContent = words;
    fitNote.title = words && `This window is too low for ${k.layout} tile${k.layout === 1 ? "" : "s"} with a chart.`;
  };
  const layoutNote = h("span", { class: "dt-layout-note warn small", hidden: true, "aria-live": "polite" });
  const customBar = h("div", { class: "dt-custom-bar", hidden: true });
  const podsHost = h("div", { class: "dt-pods", hidden: true });
  const grid = h("div", { class: `dt-grid dt-n${k.layout}` });
  const seg = h("div", { class: "seg dt-layouts", role: "group", "aria-label": "Tiles" });
  const body = h("div", { class: "dt-body" });
  const l2Handles = new Map<string, { show: (s: string) => void; stop: () => void }>();
  const l2Pending = new Set<string>();
  const wiredTiles = new WeakSet<HTMLElement>();
  const tileBalances = new Map<number, TileBalanceSnap>();
  let globalAccts: Acct[] = [];
  let dockStructKey = "";
  /** The big tile whose whole order area its chart was fitted to; a tile made again is fitted anew. */
  let bigFitted: HTMLElement | null = null;
  /** A fit put off until nothing is in play and the pointer has left. */
  let bigWaits = false;
  /** The grid's charts were fitted to the window with every order form there. */
  let gridFitted = false;
  let gridWaits = false;
  let layoutNoteTimer: ReturnType<typeof setTimeout> | null = null;

  const dockAllBtn = h(
    "button",
    {
      type: "button",
      class: "dt-dock-all",
      hidden: true,
      title: "Snap every undocked tile, Level 2 dock, and group back into the layout",
      onclick: () => {
        persistPrefs(dockAllFloating(prefs));
        applyLayoutStyles();
      },
    },
    "Dock all",
  ) as HTMLButtonElement;

  const sayLayoutNote = (msg: string) => {
    layoutNote.textContent = msg;
    layoutNote.hidden = false;
    if (layoutNoteTimer) clearTimeout(layoutNoteTimer);
    layoutNoteTimer = setTimeout(() => {
      layoutNote.hidden = true;
      layoutNote.textContent = "";
    }, 3500);
  };

  /** Why the tiles cannot be made again now, or null: that ends every Preview they hold. */
  const heldUp = (): string | null => {
    if (tiles.some((t) => t.sending() !== null)) return "Wait for the order Send in progress before moving tiles.";
    if (tiles.some((t) => t.inPlay())) return "A Preview is held: send it or clear it before moving tiles.";
    return null;
  };
  const canRestructure = (): boolean => {
    const why = heldUp();
    if (why) sayLayoutNote(why);
    return !why;
  };

  const paintBalanceBar = () => {
    interface BarEntry {
      key: string;
      live: boolean;
      label: string;
      primaryLabel: string;
      primaryVal: number | null;
      bp: number | null;
      cash: number | null;
      dayPnl: number | null;
      stale: boolean;
      src: string;
      /** By the first tile that trades it. */
      turn: number;
    }
    const entries: BarEntry[] = [];
    const traded = [...tileBalances].filter(([i]) => i < k.layout).sort(([a], [b]) => a - b).map(([, snap]) => snap);
    const turnOf = (trades: (snap: TileBalanceSnap) => boolean) => {
      const i = traded.findIndex(trades);
      return i < 0 ? traded.length : i;
    };
    const visibleAccts = globalAccts.filter((a) => !a.hidden);
    if (visibleAccts.length) {
      for (const a of visibleAccts) {
        const fig = (key: string) => a.figures.find((f) => f.key === key)?.value ?? null;
        const eq = fig("equity") ?? fig("portfolio_value");
        const bp = fig("buying_power") ?? a.available;
        const cash = fig("cash") ?? a.cash;
        const day = a.pnls.find((p) => p.key === "day");
        const primaryLabel = eq !== null ? "VALUE" : bp !== null ? "BP" : "CASH";
        const primaryVal = eq !== null ? eq : bp !== null ? bp : cash;
        entries.push({
          key: a.key,
          live: a.live,
          label: a.label,
          primaryLabel,
          primaryVal,
          bp,
          cash,
          dayPnl: day && Number.isFinite(day.dollars) ? day.dollars : null,
          stale: !a.read || a.stale,
          src: a.figures[0]?.src ?? a.broker,
          turn: turnOf((snap) => (snap.account ? snap.account === a.key : snap.broker === a.broker.toLowerCase() && snap.live === a.live)),
        });
      }
    } else {
      const seen = new Set<string>();
      for (const snap of tileBalances.values()) {
        if (seen.has(snap.key)) continue;
        seen.add(snap.key);
        const primaryLabel = snap.equity !== null ? "VALUE" : snap.buyingPower !== null ? "BP" : "CASH";
        const primaryVal = snap.equity !== null ? snap.equity : snap.buyingPower !== null ? snap.buyingPower : snap.cash;
        entries.push({
          key: snap.key,
          live: snap.live,
          label: snap.label,
          primaryLabel,
          primaryVal,
          bp: snap.buyingPower,
          cash: snap.cash,
          dayPnl: snap.dayPnl,
          stale: snap.stale,
          src: snap.src,
          turn: turnOf((x) => x.key === snap.key),
        });
      }
    }
    entries.sort((a, b) => a.turn - b.turn || Number(b.live) - Number(a.live));
    balances.el.hidden = entries.length === 0;
    clear(
      balanceBar,
      ...entries.map((e) => {
        const meta: (HTMLElement | null)[] = [];
        if (e.bp !== null && e.primaryLabel !== "BP") meta.push(h("span", {}, `BP ${money(e.bp)}`));
        if (e.cash !== null && e.primaryLabel !== "CASH") meta.push(h("span", {}, `Cash ${money(e.cash)}`));
        if (e.dayPnl !== null) {
          meta.push(
            h(
              "span",
              { class: e.dayPnl > 0 ? "up" : e.dayPnl < 0 ? "down" : "" },
              `Day ${e.dayPnl > 0 ? "+" : ""}${money(e.dayPnl)}`,
            ),
          );
        }
        if (e.stale) meta.push(h("span", { class: "dt-bal-stale" }, "STALE"));
        return h(
          "div",
          { class: `dt-bal-card${e.live ? " is-live" : " is-paper"}${e.stale ? " is-stale" : ""}`, title: e.src },
          h(
            "div",
            { class: "dt-bal-top" },
            h("span", { class: `dt-bal-mode ${e.live ? "is-live" : "is-paper"}` }, e.live ? "LIVE" : "PAPER"),
            h("span", { class: "dt-bal-name" }, e.label),
          ),
          h(
            "div",
            { class: "dt-bal-valrow" },
            h("span", { class: "dt-bal-lbl" }, e.primaryLabel),
            h("span", { class: "dt-bal-primary" }, e.primaryVal !== null ? money(e.primaryVal) : "—"),
          ),
          meta.length ? h("div", { class: "dt-bal-meta" }, ...meta) : null,
        );
      }),
    );
  };

  const persistPrefs = (next: DaytradePrefs) => {
    prefs = next;
    saveDaytradePrefs(prefs);
  };

  const structKeyOf = (p: DaytradePrefs, count: number) =>
    `${orderedTileIndices(p, count).join(",")}|${p.docks.map((d) => `${d.id}:${d.tiles.filter((t) => t < count).join(",")}`).join(";")}`;

  const stopAllL2 = () => {
    for (const hnd of l2Handles.values()) hnd.stop();
    l2Handles.clear();
    l2Pending.clear();
  };

  const dockSym = (d: DaytradeDock): string => {
    const active = d.tiles.includes(d.activeTile) ? d.activeTile : d.tiles[0];
    if (active !== undefined && tiles[active]) {
      const s = tiles[active].symbol();
      if (s) return s;
    }
    return d.adjacent[0] ?? "SPY";
  };

  const syncDockBadges = () => {
    for (let i = 0; i < tiles.length; i++) {
      const d = dockForTile(prefs, i);
      tiles[i].setGroupBadge(d ? { id: d.id, name: d.name, color: d.color, active: d.activeTile === i } : null);
    }
  };

  const applyLayoutStyles = () => {
    const floatCount = countFloating(prefs, k.layout);
    dockAllBtn.hidden = floatCount === 0;
    dockAllBtn.textContent = floatCount > 0 ? `Dock all (${floatCount})` : "Dock all";

    let turnedBig = false;
    const oneBig = prefs.bigTile !== null && Boolean(tiles[prefs.bigTile]) && !prefs.tileFloats[prefs.bigTile]?.floating;
    for (let i = 0; i < tiles.length; i++) {
      const t = tiles[i];
      const fbox = prefs.tileFloats[i];
      const isFloat = Boolean(fbox?.floating);
      applyFloatStyle(t.el, fbox, 260, 220);
      t.setFloating(isFloat);
      // Only the grid has wide tiles, and refitGrid may have to wait.
      if (isFloat || t.el.parentElement !== grid) t.el.classList.remove("dt-wide", "dt-mid");
      const sz = prefs.tileSizes[i];
      const big = !isFloat && prefs.bigTile === i;
      if (big && !t.el.classList.contains("dt-big")) turnedBig = true;
      t.setBig(big);
      const small = oneBig && !big && !isFloat;
      t.el.classList.toggle("dt-small", small);
      if (small) t.el.style.setProperty("--dt-tile-chart-h", `${Math.min(sz?.chartHeightPx ?? SMALL_CHART_H, SMALL_CHART_H)}px`);
      else if (!big) {
        if (!isFloat && sz?.chartHeightPx) t.el.style.setProperty("--dt-tile-chart-h", `${sz.chartHeightPx}px`);
        else t.el.style.removeProperty("--dt-tile-chart-h");
      }
      if (big) t.el.style.gridColumn = "1 / -1";
      else if (!isFloat && sz?.colSpan && sz.colSpan > 1) t.el.style.gridColumn = `span ${sz.colSpan}`;
      else t.el.style.gridColumn = "";
      t.el.style.order = big ? "-1" : "";
      if (!big && !isFloat && sz?.widthPx) t.el.style.maxWidth = `${sz.widthPx}px`;
      else t.el.style.maxWidth = "";
    }

    for (const d of prefs.docks) {
      const podEl = podsHost.querySelector<HTMLElement>(`.dt-pod[data-pod-id="${d.id}"]`);
      const dockEl = podsHost.querySelector<HTMLElement>(`.dt-dock[data-dock-id="${d.id}"]`);
      if (podEl) {
        podEl.dataset.dockSide = d.side;
        podEl.style.setProperty("--dt-dock-w", `${d.widthPx}px`);
        podEl.style.setProperty("--dt-dock-h", `${d.heightPx}px`);
        podEl.classList.toggle("collapsed", d.collapsed);
        podEl.classList.toggle("dock-floating", d.dockFloat.floating);
        applyFloatStyle(podEl, d.podFloat, 340, 260);
        const podFloatBtn = podEl.querySelector<HTMLButtonElement>(".dt-pod-float-btn");
        if (podFloatBtn) {
          podFloatBtn.textContent = d.podFloat.floating ? "↙ Dock Group" : "↗ Undock Group";
          podFloatBtn.setAttribute("aria-pressed", String(d.podFloat.floating));
        }
        for (const btn of podEl.querySelectorAll<HTMLButtonElement>(".dt-side-btn")) {
          btn.setAttribute("aria-pressed", String(btn.dataset.side === d.side));
        }
      }
      if (dockEl) {
        dockEl.style.setProperty("--dt-dock-w", `${d.widthPx}px`);
        dockEl.style.setProperty("--dt-dock-h", `${d.heightPx}px`);
        applyFloatStyle(dockEl, d.dockFloat, 240, 220);
        const dockFloatBtn = dockEl.querySelector<HTMLButtonElement>(".dt-dock-float-btn");
        if (dockFloatBtn) {
          dockFloatBtn.textContent = d.dockFloat.floating ? "↙ Dock" : "↗";
          dockFloatBtn.title = d.dockFloat.floating ? "Dock Level 2 back into group" : "Undock Level 2 (float freely)";
          dockFloatBtn.setAttribute("aria-pressed", String(d.dockFloat.floating));
        }
      }
    }
    if (turnedBig) fitBig();
    else refitBig();
    refitGrid();
  };

  const roomy = () => typeof window.matchMedia === "function" && window.matchMedia("(min-width: 761px)").matches;
  /** A tile whose chart nobody gave a height, by hand or in Customize: it is fitted to the window. */
  const fitsWindow = (t: Tile) => t.el.parentElement === grid && !prefs.chartHeight && prefs.bigTile === null && roomy();

  /** One height for the grid's charts: what the window leaves once a tile's order rows are in view, with the room a position's line takes. A Preview's answer comes over the chart and takes none. */
  function fitGrid() {
    gridWaits = false;
    const els = tiles.filter((t, i) => t.el.parentElement === grid && !prefs.tileFloats[i]?.floating).map((t) => t.el);
    for (const el of els) {
      const w = roomy() && prefs.bigTile === null ? el.clientWidth : 0;
      el.classList.toggle("dt-wide", w >= WIDE_TILE);
      el.classList.toggle("dt-mid", w >= MID_TILE && w < WIDE_TILE);
      if (w >= WIDE_TILE) el.style.setProperty("--dt-order-w", `${Math.round(Math.min(ORDER_W.most, Math.max(ORDER_W.least, w * ORDER_W.share)))}px`);
    }
    const fitted = tiles.filter((t, i) => els.includes(t.el) && fitsWindow(t) && !prefs.tileSizes[i]?.chartHeightPx);
    const own = fitted.map((t) => t.el);
    /** The ones measured: a tile with no symbol has no chart, and only takes its place in the rows. */
    const full = fitted.filter((t) => t.symbol()).map((t) => t.el);
    if (!own.length) {
      sayFit("");
      return void grid.style.removeProperty("--dt-chart-h");
    }
    if (!full.length) return;
    /** What a tile needs beside its chart: down to a position's line, to the halts row, to the prices. */
    const need = [0, 0, 0];
    /** Beside a chart, the order area's own height, and whether its prices are out of view. */
    let column = 0;
    let out = false;
    for (const el of full) {
      const chartH = chartBox(el)?.getBoundingClientRect().height ?? 0;
      if (!(chartH > 0)) return;
      const end = (s: string) => el.querySelector(s)?.getBoundingClientRect().bottom ?? 0;
      const top = el.getBoundingClientRect().top;
      const above = chartH + top;
      const prices = end(".dt-sides");
      const rows = Math.max(prices, end(".dt-order > .hlines"));
      if (el.classList.contains("dt-wide")) {
        need.fill(Math.max(need[0], end(".dt-chart") + CHART_BAR_H + TILE_FOOT - above));
        column = Math.max(column, rows + POS_LINE_H + TILE_FOOT - top);
        out ||= prices + window.scrollY > window.innerHeight;
        continue;
      }
      const ends = [rows + POS_LINE_H + TILE_FOOT, rows + ROW_FOOT, prices + ROW_FOOT];
      ends.forEach((at, i) => (need[i] = Math.max(need[i], Math.max(at, end(".dt-chart-bar") + TILE_FOOT) - above)));
    }
    gridFitted = full.every((el) => el.querySelector(".dt-form"));
    const usual = autoChartH(full[0]);
    const room = window.innerHeight - (grid.getBoundingClientRect().top + window.scrollY);
    const cols = new Set(own.map((el) => Math.round(el.getBoundingClientRect().left))).size;
    const rows = Math.min(Math.ceil(own.length / cols), Math.max(1, Math.floor(room / Math.max(need[1] + usual, column))));
    const left = need.map((n) => Math.floor(room / rows - n));
    // The chart gives way for as much as can be in view; where not even the prices can be, that would gain nothing.
    const seen = left.findIndex((px) => px >= SMALL_CHART_H);
    sayFit(seen < 0 || out ? "Scroll down for Preview" : "");
    const px = Math.min(TILE_MAX_CHART_H, full[0].clientWidth, seen < 0 ? usual : left[seen]);
    if (Math.abs(px - parseFloat(grid.style.getPropertyValue("--dt-chart-h"))) < 2) return;
    grid.style.setProperty("--dt-chart-h", `${px}px`);
  }
  /** As for the big tile: never while a Preview or Send is in play, nor from the rows with the pointer over the tiles, or on a touch screen, where a finger is not seen coming. Nor while a chart has the whole window. */
  function refitGrid(fromRows = false) {
    const near = () => grid.matches(":hover") || (typeof window.matchMedia === "function" && window.matchMedia("(hover: none)").matches);
    gridWaits = tiles.some((x) => x.inPlay()) || !!grid.querySelector(".full-chart") || (fromRows && gridFitted && near());
    if (!gridWaits) fitGrid();
  }

  /** Gives the big tile's chart all the window's height its other rows leave, and never less than its usual height. */
  function fitBig() {
    const i = prefs.bigTile;
    const t = i === null ? undefined : tiles[i];
    bigWaits = false;
    if (i === null || !t || !t.el.classList.contains("dt-big")) return;
    const tileH = t.el.getBoundingClientRect().height;
    const chartH = chartBox(t.el)?.getBoundingClientRect().height ?? 0;
    if (!(tileH > 0) || !(chartH > 0)) return;
    const keys = document.querySelector("nav.fkeys")?.getBoundingClientRect().height ?? 0;
    const usual = prefs.tileSizes[i]?.chartHeightPx ?? prefs.chartHeight ?? autoChartH(t.el);
    const px = Math.round(Math.min(TILE_MAX_CHART_H, Math.max(usual, window.innerHeight - keys - 16 - (tileH - chartH))));
    if (t.el.querySelector(".dt-form")) bigFitted = t.el;
    const next = `${px}px`;
    if (t.el.style.getPropertyValue("--dt-tile-chart-h") !== next) t.el.style.setProperty("--dt-tile-chart-h", next);
  }

  /**
   * After the window or the tile's own rows changed: never while a Preview or Send is in play in any tile, nor from the rows with the pointer over the tile,
   * so no button moves from under it. What is put off is done once it may be.
   */
  function refitBig(fromWindow = false) {
    const t = prefs.bigTile === null ? undefined : tiles[prefs.bigTile];
    if (!t) return;
    bigWaits = tiles.some((x) => x.inPlay()) || (!fromWindow && bigFitted === t.el && t.el.matches(":hover"));
    if (!bigWaits) fitBig();
  }
  const onLeaveBig = () => refitBig();
  const onResize = () => {
    refitBig(true);
    refitGrid();
  };
  /** Changes the layout with what was pressed kept where it is on the screen, as far as the page scrolls. */
  const keepPlace = (el: HTMLElement | null, change: () => void) => {
    const was = el?.getBoundingClientRect().top ?? 0;
    change();
    const by = (el?.getBoundingClientRect().top ?? 0) - was;
    if (Math.abs(by) >= 1) window.scrollBy(0, by);
  };
  const bigSizes = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(() => refitBig());
  const gridSizes = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(() => refitGrid(true));

  function wireTileInteractions(t: Tile, idx: number) {
    if (wiredTiles.has(t.el)) return;
    wiredTiles.add(t.el);
    wireFloatingDrag({
      el: t.el,
      handle: t.getDragHandle(),
      isFloating: () => Boolean(prefs.tileFloats[idx]?.floating),
      getBox: () => prefs.tileFloats[idx] ?? defaultTileFloat(idx),
      onCommit: ({ x, y }) => {
        persistPrefs(setTileFloat(prefs, idx, { x, y }));
      },
      onDropCheck: (x, y) => {
        const candidates: DropHit[] = [];
        for (const d of prefs.docks) {
          const podEl = podsHost.querySelector<HTMLElement>(`.dt-pod[data-pod-id="${d.id}"]`);
          if (podEl && !d.tiles.includes(idx)) {
            candidates.push({
              target: podEl,
              hint: heldUp() ?? `Drop to group with ${d.name}`,
              apply: () => {
                if (!canRestructure()) return;
                persistPrefs(assignTileToDock(prefs, idx, d.id));
                rebuildPods();
              },
            });
          }
        }
        for (let j = 0; j < tiles.length; j++) {
          if (j === idx || dockForTile(prefs, j)) continue;
          candidates.push({
            target: tiles[j].el,
            hint: heldUp() ?? `Drop to group with Tile #${j + 1}`,
            apply: () => {
              if (!canRestructure()) return;
              persistPrefs(groupTilesTogether(prefs, idx, j));
              rebuildPods();
            },
          });
        }
        return hitTestDrop(x, y, t.el, candidates);
      },
    });

    wireFloatingResize({
      el: t.el,
      isFloating: () => Boolean(prefs.tileFloats[idx]?.floating),
      getBox: () => prefs.tileFloats[idx] ?? defaultTileFloat(idx),
      minW: 260,
      minH: 220,
      onCommit: (box) => {
        persistPrefs(setTileFloat(prefs, idx, box));
      },
    });

    wireDockedTileResize({
      tileEl: t.el,
      isFloating: () => Boolean(prefs.tileFloats[idx]?.floating),
      getSize: () => prefs.tileSizes[idx],
      onColumns: (n, shares) => {
        persistPrefs(setTracks(prefs, n, shares));
        paintTracks(grid, prefs.tracks);
      },
      onCommit: (patch, handle) => {
        const next = setTileSize(prefs, idx, patch);
        persistPrefs(patch.chartHeightPx !== undefined && next.bigTile === idx ? setBigTile(next, null) : next);
        keepPlace(handle, applyLayoutStyles);
      },
      onReset: (handle) => {
        const next = setTileSize(prefs, idx, null);
        persistPrefs(next.bigTile === idx ? setBigTile(next, null) : next);
        keepPlace(handle, applyLayoutStyles);
      },
    });

    wireDockedDrag({
      el: t.el,
      handle: t.getDragHandle(),
      isFloating: () => Boolean(prefs.tileFloats[idx]?.floating),
      onDropCheck: (x, y) => {
        const candidates: DropHit[] = [];
        const why = heldUp();
        const from = dockForTile(prefs, idx);
        for (let j = 0; j < tiles.length; j++) {
          const to = dockForTile(prefs, j);
          const same = to?.id === from?.id;
          // The big tile is shown first wherever its place is: changing places in its own group would show nothing.
          if (j === idx || prefs.tileFloats[j]?.floating || (same && prefs.bigTile === idx)) continue;
          candidates.push({
            target: tiles[j].el,
            hint: why ?? (same ? `Let go to change places with tile ${j + 1}` : to ? `Let go to move it to ${to.name}` : "Let go to take it out of its group"),
            apply: () => {
              if (!canRestructure()) return;
              persistPrefs(same ? swapTiles(prefs, idx, j, k.layout) : reorderTile(assignTileToDock(prefs, idx, to?.id ?? null), idx, j, k.layout));
              rebuildPods();
            },
          });
        }
        for (const d of prefs.docks) {
          const podEl = podsHost.querySelector<HTMLElement>(`.dt-pod[data-pod-id="${d.id}"]`);
          if (!podEl || d.tiles.includes(idx)) continue;
          candidates.push({
            target: podEl,
            hint: why ?? `Let go to move it to ${d.name}`,
            apply: () => {
              if (!canRestructure()) return;
              persistPrefs(assignTileToDock(prefs, idx, d.id));
              rebuildPods();
            },
          });
        }
        return hitTestDrop(x, y, t.el, candidates);
      },
      onFloat: (box) => {
        const next = setTileFloat(prefs, idx, { floating: true, ...box });
        persistPrefs(next.bigTile === idx ? setBigTile(next, null) : next);
        applyLayoutStyles();
      },
    });
    bigSizes?.observe(t.el);
    for (const part of [t.el, t.el.querySelector(".dt-chart")]) if (part) gridSizes?.observe(part);
    t.el.addEventListener("pointerleave", onLeaveBig);
  }

  const syncL2ForDock = (d: DaytradeDock) => {
    if (d.collapsed) return;
    const hnd = l2Handles.get(d.id);
    if (hnd) hnd.show(dockSym(d));
  };

  const applyChrome = () => {
    pageEl.classList.toggle("dt-hide-draw", !prefs.showDrawTools);
    pageEl.classList.toggle("dt-hide-ranges", !prefs.showRanges);
    pageEl.classList.toggle("dt-hide-inds", !prefs.showIndStrip);
    pageEl.classList.toggle("dt-hide-news", !prefs.showNewsPins);
    pageEl.classList.toggle("dt-hide-order", !prefs.showOrderBox);
    const colCls = prefs.columns === "auto" ? "" : ` dt-cols-${prefs.columns}`;
    grid.className = `dt-grid dt-n${k.layout}${colCls}`;
    for (const pg of podsHost.querySelectorAll<HTMLElement>(".dt-pod-grid")) {
      pg.className = `dt-pod-grid${colCls}`;
    }
    paintTracks(grid, prefs.tracks);
    if (prefs.chartHeight) pageEl.style.setProperty("--dt-chart-h", `${prefs.chartHeight}px`);
    else pageEl.style.removeProperty("--dt-chart-h");
  };

  function make(i: number): Tile {
    return daytradeTile({
      index: i,
      where: `${key}.${win}`,
      kept: k.tiles[i],
      ...host.forTile,
      save: (t) => {
        k.tiles[i] = t;
        keepPart(key, (now) => (now.tiles[i] = t));
      },
      onFocus: () => {
        const d = dockForTile(prefs, i);
        if (!d || d.activeTile === i) return;
        persistPrefs(setDockActiveTile(prefs, d.id, i));
        syncDockBadges();
        paintDockControls();
        syncL2ForDock(dockForTile(prefs, i) ?? d);
      },
      onSymbolChange: () => {
        const d = dockForTile(prefs, i);
        if (!d) return;
        paintDockControls();
        if (d.activeTile === i) syncL2ForDock(d);
      },
      onBalance: (snap) => {
        if (snap) tileBalances.set(i, snap);
        else tileBalances.delete(i);
        paintBalanceBar();
      },
      onToggleFloat: () => {
        const cur = prefs.tileFloats[i] ?? defaultTileFloat(i);
        const next = setTileFloat(prefs, i, cur.floating ? { floating: false } : { floating: true, ...insideWindow(prefs.tileFloats[i] ? cur : { ...cur, h: Math.max(cur.h, window.innerHeight * 0.8) }) });
        persistPrefs(next.bigTile === i ? setBigTile(next, null) : next);
        applyLayoutStyles();
      },
      onToggleBig: () => {
        const on = prefs.bigTile !== i;
        const t = tiles[i];
        const wide = () => t?.el.getBoundingClientRect().width ?? 0;
        const was = wide();
        persistPrefs(setBigTile(prefs, on ? i : null));
        if (on) {
          applyLayoutStyles();
          t?.el.scrollIntoView?.({ block: "start" });
        } else keepPlace(t?.el.querySelector<HTMLElement>(".dt-big-btn") ?? null, applyLayoutStyles);
        // A wider or narrower chart keeps its bars' size: once it has its new width, the range is shown whole again.
        if (t && Math.abs(wide() - was) > was * 0.05) setTimeout(() => t.fitChart(), 150);
      },
      onMoveOrder: (delta) => {
        if (!canRestructure()) return;
        const next = moveTileOrder(prefs, i, delta, k.layout);
        if (next === prefs) return;
        persistPrefs(next);
        rebuildPods();
      },
      onAssignGroup: (dockId) => {
        if (!canRestructure()) return;
        persistPrefs(assignTileToDock(prefs, i, dockId));
        rebuildPods();
        paintCustomBar();
      },
      onCreateGroup: () => {
        if (!canRestructure()) return;
        const added = addDock(prefs, 0);
        const newId = added.docks[added.docks.length - 1].id;
        persistPrefs(assignTileToDock(added, i, newId));
        rebuildPods();
        paintCustomBar();
      },
      getGroups: () => prefs.docks.map((d) => ({ id: d.id, name: d.name, color: d.color })),
    });
  }

  const customBtn = h(
    "button",
    {
      type: "button",
      class: "dt-custom-toggle",
      "aria-pressed": "false",
      onclick: () => {
        customOpen = !customOpen;
        customBtn.setAttribute("aria-pressed", String(customOpen));
        customBar.hidden = !customOpen;
        if (customOpen) paintCustomBar();
      },
    },
    "Customize",
  ) as HTMLButtonElement;

  const paintCustomBar = () => {
    const colBtn = (v: DaytradeCols, lbl: string) =>
      h(
        "button",
        {
          type: "button",
          "aria-pressed": String(prefs.columns === v),
          onclick: () => {
            persistPrefs({ ...prefs, columns: v });
            applyChrome();
            refitGrid();
            paintCustomBar();
          },
        },
        lbl,
      );
    const hBtn = (v: DaytradeChartH | null, lbl: string) =>
      h(
        "button",
        {
          type: "button",
          "aria-pressed": String(prefs.chartHeight === v),
          onclick: () => {
            // One height for every tile: heights set by hand and a big chart give way to it.
            let next = setBigTile({ ...prefs, chartHeight: v }, null);
            for (const i of Object.keys(next.tileSizes)) next = setTileSize(next, Number(i), { chartHeightPx: undefined });
            persistPrefs(next);
            applyChrome();
            applyLayoutStyles();
            paintCustomBar();
          },
        },
        lbl,
      );
    const visBtn = (keyName: "showNewsPins" | "showDrawTools" | "showRanges" | "showIndStrip" | "showOrderBox", lbl: string) =>
      h(
        "button",
        {
          type: "button",
          "aria-pressed": String(prefs[keyName]),
          onclick: () => {
            persistPrefs({ ...prefs, [keyName]: !prefs[keyName] });
            applyChrome();
            paintCustomBar();
          },
        },
        lbl,
      );
    clear(
      customBar,
      h(
        "div",
        { class: "dt-custom-row" },
        h("span", { class: "label" }, "Cols"),
        colBtn("auto", "Auto"),
        colBtn(1, "1"),
        colBtn(2, "2"),
        colBtn(3, "3"),
        colBtn(4, "4"),
        h("span", { class: "label" }, "Chart H"),
        hBtn(null, "Auto"),
        hBtn(200, "S (200)"),
        hBtn(260, "M (260)"),
        hBtn(340, "L (340)"),
        hBtn(440, "XL (440)"),
      ),
      h(
        "div",
        { class: "dt-custom-row" },
        h("span", { class: "label" }, "Show"),
        visBtn("showNewsPins", "News [N]"),
        visBtn("showDrawTools", "Draw Tools"),
        visBtn("showRanges", "Ranges"),
        visBtn("showIndStrip", "Ind Strip"),
        visBtn("showOrderBox", "Order Box"),
        h("span", { class: "label" }, "L2 Docks"),
        h(
          "button",
          {
            type: "button",
            onclick: () => {
              if (!canRestructure()) return;
              persistPrefs(addDock(prefs, k.layout));
              rebuildPods();
              paintCustomBar();
            },
          },
          "+ L2 Dock",
        ),
        h(
          "button",
          {
            type: "button",
            onclick: () => {
              if (!canRestructure()) return;
              persistPrefs(applyPodPreset(prefs, k.layout));
              rebuildPods();
              paintCustomBar();
            },
          },
          "1 L2 / 3–4 Tiles",
        ),
        prefs.docks.length
          ? h(
              "button",
              {
                type: "button",
                onclick: () => {
                  if (!canRestructure()) return;
                  persistPrefs({ ...prefs, docks: [] });
                  rebuildPods();
                  paintCustomBar();
                },
              },
              "Clear Docks",
            )
          : null,
        h(
          "button",
          {
            type: "button",
            onclick: () => {
              if (!canRestructure()) return;
              persistPrefs(resetDaytradePrefs());
              rebuildPods();
              paintCustomBar();
            },
          },
          "Reset",
        ),
      ),
    );
  };

  function mountDockL2(d: DaytradeDock, l2Host: HTMLElement) {
    if (d.collapsed || l2Handles.has(d.id) || l2Pending.has(d.id)) return;
    l2Pending.add(d.id);
    void import("../panels/level2").then((mod) => {
      l2Pending.delete(d.id);
      if (ended || !l2Host.isConnected) return;
      const curDock = prefs.docks.find((x) => x.id === d.id);
      if (!curDock || curDock.collapsed) return;
      const p = mod.level2Panel({
        symbol: () => dockSym(prefs.docks.find((x) => x.id === d.id) ?? d),
      });
      l2Handles.set(d.id, p);
      clear(l2Host, p.el);
    });
  }

  function paintDockControls() {
    for (const d of prefs.docks) {
      const dockEl = podsHost.querySelector<HTMLElement>(`.dt-dock[data-dock-id="${d.id}"]`);
      if (!dockEl) continue;
      const podEl = dockEl.closest(".dt-pod");
      podEl?.classList.toggle("collapsed", d.collapsed);
      const tilesRow = dockEl.querySelector<HTMLElement>(".dt-dock-tiles");
      if (tilesRow) {
        const assigned = d.tiles.filter((i) => i < tiles.length);
        clear(
          tilesRow,
          h("span", { class: "label" }, "Locked"),
          ...assigned.map((idx) => {
            const sym = tiles[idx]?.symbol() || "—";
            return h(
              "button",
              {
                type: "button",
                "aria-pressed": String(d.activeTile === idx),
                onclick: () => {
                  persistPrefs(setDockActiveTile(prefs, d.id, idx));
                  syncDockBadges();
                  paintDockControls();
                  syncL2ForDock(prefs.docks.find((x) => x.id === d.id) ?? d);
                },
              },
              `#${idx + 1} ${sym}`,
            );
          }),
        );
      }
      const lockRow = dockEl.querySelector<HTMLElement>(".dt-dock-lock");
      if (lockRow) {
        clear(
          lockRow,
          h("span", { class: "label" }, "Assign"),
          ...Array.from({ length: k.layout }, (_, idx) =>
            h(
              "button",
              {
                type: "button",
                "aria-pressed": String(d.tiles.includes(idx)),
                onclick: () => {
                  if (!canRestructure()) return;
                  persistPrefs(toggleDockTile(prefs, d.id, idx));
                  rebuildPods();
                },
              },
              `T${idx + 1}`,
            ),
          ),
        );
      }
      const adjRow = dockEl.querySelector<HTMLElement>(".dt-dock-adj");
      if (adjRow) {
        const form = h(
          "form",
          {
            class: "dt-adj-form",
            onsubmit: (e: Event) => {
              e.preventDefault();
              const inp = (e.currentTarget as HTMLFormElement).querySelector("input") as HTMLInputElement;
              const next = addAdjacentTicker(prefs, d.id, inp.value);
              inp.value = "";
              persistPrefs(next);
              paintDockControls();
            },
          },
          h("input", { type: "text", placeholder: "+ Ticker", "aria-label": `Add adjacent ticker to ${d.name}`, maxlength: "12" }),
          h("button", { type: "submit" }, "+"),
        );
        clear(
          adjRow,
          h("span", { class: "label" }, "Adj"),
          ...d.adjacent.map((sym) =>
            h(
              "span",
              { class: "dt-adj-chip" },
              h(
                "button",
                {
                  type: "button",
                  title: `Load ${sym} into Tile #${d.activeTile + 1} & L2`,
                  onclick: () => {
                    const targetIdx = d.tiles.includes(d.activeTile) ? d.activeTile : d.tiles[0];
                    if (targetIdx !== undefined && tiles[targetIdx]) {
                      tiles[targetIdx].setSymbol(sym);
                    }
                    syncL2ForDock(prefs.docks.find((x) => x.id === d.id) ?? d);
                  },
                },
                sym,
              ),
              h(
                "button",
                {
                  type: "button",
                  "aria-label": `Remove ${sym}`,
                  onclick: () => {
                    persistPrefs(removeAdjacentTicker(prefs, d.id, sym));
                    paintDockControls();
                  },
                },
                "×",
              ),
            ),
          ),
          form,
        );
      }
    }
  }

  function rebuildPods() {
    const nextStruct = structKeyOf(prefs, k.layout);
    const needRebuild = nextStruct !== dockStructKey || tiles.length !== k.layout;
    if (!needRebuild) {
      applyChrome();
      applyLayoutStyles();
      syncDockBadges();
      paintDockControls();
      return;
    }
    stopAllL2();
    for (const t of tiles) t.dispose("A Send was on its way when the layout changed: its answer shows here.");
    tiles = Array.from({ length: k.layout }, (_, i) => {
      const t = make(i);
      wireTileInteractions(t, i);
      return t;
    });
    dockStructKey = nextStruct;
    clear(podsHost);
    clear(grid);

    const order = orderedTileIndices(prefs, k.layout);
    if (!prefs.docks.length) {
      podsHost.hidden = true;
      grid.hidden = false;
      for (const idx of order) grid.append(tiles[idx].el);
    } else {
      podsHost.hidden = false;
      const claimed = new Set<number>();
      for (const d of prefs.docks) {
        const podGrid = h("div", { class: "dt-pod-grid" });
        const orderedDockTiles = order.filter((idx) => d.tiles.includes(idx));
        for (const idx of orderedDockTiles) {
          if (idx >= 0 && idx < tiles.length && !claimed.has(idx)) {
            claimed.add(idx);
            podGrid.append(tiles[idx].el);
          }
        }
        const l2Host = h("div", { class: "dt-dock-l2", hidden: d.collapsed });
        const renameAction = async () => {
          const cur = prefs.docks.find((x) => x.id === d.id) ?? d;
          const nextName = await askText("Rename Level 2 dock", cur.name);
          if (nextName && nextName.trim()) {
            const clean = nextName.trim().slice(0, 32);
            persistPrefs(renameDock(prefs, d.id, clean));
            nameBtn.textContent = clean;
            podNameBtn.textContent = clean;
            syncDockBadges();
          }
        };
        const podNameBtn = h(
          "span",
          { class: "dt-dock-name", title: "Double-click to rename group", ondblclick: renameAction },
          d.name,
        );
        const nameBtn = h(
          "span",
          { class: "dt-dock-name", title: "Double-click to rename dock", ondblclick: renameAction },
          d.name,
        );
        const podGrip = h("span", { class: "dt-drag-grip", title: "Drag to move or reorder group", "aria-hidden": "true" }, "⠿");
        const dockGrip = h("span", { class: "dt-drag-grip", title: "Drag floating Level 2 dock", "aria-hidden": "true" }, "⠿");
        const sideBtn = (side: DockSide, label: string, title: string) =>
          h(
            "button",
            {
              type: "button",
              class: "dt-side-btn",
              "data-side": side,
              "aria-pressed": String(d.side === side),
              title,
              onclick: () => {
                persistPrefs(setDockSide(prefs, d.id, side));
                applyLayoutStyles();
              },
            },
            label,
          );
        const podFloatBtn = h(
          "button",
          {
            type: "button",
            class: "dt-pod-float-btn",
            "aria-pressed": String(d.podFloat.floating),
            title: "Undock or dock this entire group (tiles + Level 2 together)",
            onclick: () => {
              const cur = prefs.docks.find((x) => x.id === d.id) ?? d;
              persistPrefs(setPodFloat(prefs, d.id, { floating: !cur.podFloat.floating }));
              applyLayoutStyles();
            },
          },
          d.podFloat.floating ? "↙ Dock Group" : "↗ Undock Group",
        );
        const podHead = h(
          "div",
          { class: "dt-pod-head" },
          podGrip,
          h("span", { class: `dt-dock-dot c-${d.color}`, "aria-hidden": "true" }),
          podNameBtn,
          h("span", { class: "dt-pod-count dim small" }, `${orderedDockTiles.length} tile${orderedDockTiles.length === 1 ? "" : "s"}`),
          h("span", { class: "spacer" }),
          h(
            "button",
            {
              type: "button",
              title: "Move group up",
              "aria-label": `Move ${d.name} up`,
              onclick: () => {
                if (!canRestructure()) return;
                const next = moveDock(prefs, d.id, -1);
                if (next === prefs) return;
                persistPrefs(next);
                rebuildPods();
              },
            },
            "▲",
          ),
          h(
            "button",
            {
              type: "button",
              title: "Move group down",
              "aria-label": `Move ${d.name} down`,
              onclick: () => {
                if (!canRestructure()) return;
                const next = moveDock(prefs, d.id, 1);
                if (next === prefs) return;
                persistPrefs(next);
                rebuildPods();
              },
            },
            "▼",
          ),
          h("span", { class: "dt-side-grp", role: "group", "aria-label": "Level 2 position" }, sideBtn("left", "L", "Dock L2 on left"), sideBtn("right", "R", "Dock L2 on right"), sideBtn("bottom", "B", "Dock L2 on bottom")),
          podFloatBtn,
        );
        const dockFloatBtn = h(
          "button",
          {
            type: "button",
            class: "dt-dock-float-btn",
            "aria-pressed": String(d.dockFloat.floating),
            title: d.dockFloat.floating ? "Dock Level 2 back into group" : "Undock Level 2 (float freely)",
            onclick: () => {
              const cur = prefs.docks.find((x) => x.id === d.id) ?? d;
              persistPrefs(setDockFloat(prefs, d.id, { floating: !cur.dockFloat.floating }));
              applyLayoutStyles();
            },
          },
          d.dockFloat.floating ? "↙ Dock" : "↗",
        );
        const dockHead = h(
          "div",
          { class: "dt-dock-head" },
          dockGrip,
          h("span", { class: `dt-dock-dot c-${d.color}`, "aria-hidden": "true" }),
          nameBtn,
          h("span", { class: "spacer" }),
          dockFloatBtn,
          h(
            "button",
            {
              type: "button",
              title: "Open Level 2 in its own browser window",
              "aria-label": `Pop out ${d.name} window`,
              onclick: () => {
                const cur = prefs.docks.find((x) => x.id === d.id) ?? d;
                openWindow(`/w/level2?symbol=${encodeURIComponent(dockSym(cur))}`);
              },
            },
            "❐",
          ),
          h(
            "button",
            {
              type: "button",
              "aria-expanded": String(!d.collapsed),
              onclick: (e: Event) => {
                const next = toggleDockCollapsed(prefs, d.id);
                persistPrefs(next);
                const cur = next.docks.find((x) => x.id === d.id)!;
                l2Host.hidden = cur.collapsed;
                (e.currentTarget as HTMLButtonElement).setAttribute("aria-expanded", String(!cur.collapsed));
                (e.currentTarget as HTMLButtonElement).textContent = cur.collapsed ? "▸" : "▾";
                dockEl.closest(".dt-pod")?.classList.toggle("collapsed", cur.collapsed);
                if (cur.collapsed) {
                  l2Handles.get(d.id)?.stop();
                  l2Handles.delete(d.id);
                  clear(l2Host);
                } else {
                  mountDockL2(cur, l2Host);
                }
              },
            },
            d.collapsed ? "▸" : "▾",
          ),
          h(
            "button",
            {
              type: "button",
              "aria-label": `Remove ${d.name}`,
              onclick: () => {
                if (!canRestructure()) return;
                persistPrefs(removeDock(prefs, d.id));
                rebuildPods();
                paintCustomBar();
              },
            },
            "×",
          ),
        );
        const dockEl = h(
          "aside",
          { class: `dt-dock c-${d.color}`, "data-dock-id": d.id },
          dockHead,
          h("div", { class: "dt-dock-tiles" }),
          h("div", { class: "dt-dock-lock" }),
          h("div", { class: "dt-dock-adj" }),
          l2Host,
        );
        const splitterEl = h("div", { class: "dt-pod-splitter", "aria-hidden": "true", title: "Drag to resize Level 2 dock" });
        const podBody = h("div", { class: "dt-pod-body" }, podGrid, splitterEl, dockEl);
        const podEl = h("div", { class: `dt-pod${d.collapsed ? " collapsed" : ""}`, "data-pod-id": d.id, "data-dock-side": d.side }, podHead, podBody);

        wireFloatingDrag({
          el: podEl,
          handle: podHead,
          isFloating: () => Boolean(prefs.docks.find((x) => x.id === d.id)?.podFloat.floating),
          getBox: () => prefs.docks.find((x) => x.id === d.id)?.podFloat ?? defaultPodFloat(0),
          onCommit: ({ x, y }) => {
            persistPrefs(setPodFloat(prefs, d.id, { x, y }));
          },
        });
        wireFloatingResize({
          el: podEl,
          isFloating: () => Boolean(prefs.docks.find((x) => x.id === d.id)?.podFloat.floating),
          getBox: () => prefs.docks.find((x) => x.id === d.id)?.podFloat ?? defaultPodFloat(0),
          minW: 340,
          minH: 260,
          onCommit: (box) => {
            persistPrefs(setPodFloat(prefs, d.id, box));
          },
        });
        wireDockedSplitter({
          podEl,
          dockEl,
          splitterEl,
          getSide: () => prefs.docks.find((x) => x.id === d.id)?.side ?? "right",
          getWidth: () => prefs.docks.find((x) => x.id === d.id)?.widthPx ?? 320,
          getHeight: () => prefs.docks.find((x) => x.id === d.id)?.heightPx ?? 460,
          onCommit: (patch) => {
            persistPrefs(resizeDock(prefs, d.id, patch));
            applyLayoutStyles();
          },
        });
        wireFloatingDrag({
          el: dockEl,
          handle: dockHead,
          isFloating: () => Boolean(prefs.docks.find((x) => x.id === d.id)?.dockFloat.floating),
          getBox: () => prefs.docks.find((x) => x.id === d.id)?.dockFloat ?? defaultDockFloat(0),
          onCommit: ({ x, y }) => {
            persistPrefs(setDockFloat(prefs, d.id, { x, y }));
          },
          onDropCheck: (x, y) =>
            hitTestDrop(x, y, dockEl, [
              {
                target: podEl,
                hint: `Drop to dock back into ${prefs.docks.find((x2) => x2.id === d.id)?.name ?? d.name}`,
                apply: () => {
                  persistPrefs(setDockFloat(prefs, d.id, { floating: false }));
                  applyLayoutStyles();
                },
              },
            ]),
        });
        wireFloatingResize({
          el: dockEl,
          isFloating: () => Boolean(prefs.docks.find((x) => x.id === d.id)?.dockFloat.floating),
          getBox: () => prefs.docks.find((x) => x.id === d.id)?.dockFloat ?? defaultDockFloat(0),
          minW: 240,
          minH: 220,
          onCommit: (box) => {
            persistPrefs(setDockFloat(prefs, d.id, box));
          },
        });
        wireDockBottomResize({
          dockEl,
          podEl,
          isFloating: () => Boolean(prefs.docks.find((x) => x.id === d.id)?.dockFloat.floating),
          getHeight: () => prefs.docks.find((x) => x.id === d.id)?.heightPx ?? 460,
          onCommit: (heightPx) => {
            persistPrefs(resizeDock(prefs, d.id, { heightPx }));
            applyLayoutStyles();
          },
        });

        wireDockedDrag({
          el: podEl,
          handle: podHead,
          isFloating: () => Boolean(prefs.docks.find((x) => x.id === d.id)?.podFloat.floating),
          onDropCheck: (x, y) =>
            hitTestDrop(
              x,
              y,
              podEl,
              prefs.docks.flatMap((o) => {
                const target = podsHost.querySelector<HTMLElement>(`.dt-pod[data-pod-id="${o.id}"]`);
                if (o.id === d.id || o.podFloat.floating || !target) return [];
                return [
                  {
                    target,
                    hint: heldUp() ?? `Let go to change places with ${o.name}`,
                    apply: () => {
                      if (!canRestructure()) return;
                      persistPrefs(swapDocks(prefs, d.id, o.id));
                      rebuildPods();
                    },
                  },
                ];
              }),
            ),
          onFloat: (box) => {
            persistPrefs(setPodFloat(prefs, d.id, { floating: true, ...box }));
            applyLayoutStyles();
          },
        });

        podsHost.append(podEl);
        if (!d.collapsed) mountDockL2(d, l2Host);
      }
      const rest = order.filter((idx) => !claimed.has(idx));
      grid.hidden = rest.length === 0;
      for (const idx of rest) grid.append(tiles[idx].el);
    }
    applyChrome();
    applyLayoutStyles();
    syncDockBadges();
    paintDockControls();
  }

  /** Only the tiles added or taken away move when no docks or custom order are set; otherwise rebuild pods cleanly. */
  function lay() {
    if (prefs.docks.length || prefs.tileOrder.length) {
      rebuildPods();
    } else {
      podsHost.hidden = true;
      grid.hidden = false;
      while (tiles.length > k.layout) {
        const t = tiles.pop()!;
        t.dispose("A Send was on its way when its tile was taken off the page: its answer shows here.");
        t.el.remove();
      }
      while (tiles.length < k.layout) {
        const idx = tiles.length;
        const t = make(idx);
        wireTileInteractions(t, idx);
        tiles.push(t);
        grid.append(t.el);
      }
      dockStructKey = structKeyOf(prefs, k.layout);
      applyChrome();
      applyLayoutStyles();
      syncDockBadges();
    }
    clear(
      seg,
      ...LAYOUTS.map((n) =>
        h(
          "button",
          {
            type: "button",
            "aria-pressed": String(n === k.layout),
            onclick: () => {
              if (n === k.layout) return;
              // Tiles in groups or in an order of their own are all made again.
              if ((prefs.docks.length || prefs.tileOrder.length) && !canRestructure()) return;
              k.layout = n;
              keepPart(key, (now) => (now.layout = n));
              lay();
            },
          },
          String(n),
        ),
      ),
    );
  }

  const popBtn = windowMode() ? null : h("button", { type: "button", class: "dt-pop", onclick: () => openWindow("/daytrade") }, "Pop out");
  const heldBtn = h("button", { type: "button", class: "dt-held", onclick: () => openWindow("/holdings") }, "Holdings");
  clear(body, h("div", { class: "dt-bar" }, h("span", { class: "label" }, "Tiles"), seg, customBtn, dockAllBtn, popBtn, heldBtn, hint(HELP, "the day-trade screen"), layoutNote, fitNote, balances.el), customBar, podsHost, grid);
  clear(pageEl, body);
  clear(root, pageEl);
  const offAccts = onAccounts((accounts) => {
    if (!root.isConnected) return;
    globalAccts = accounts;
    paintBalanceBar();
  });
  lay();

  const off = bus(BUS).on((m) => {
    if (!root.isConnected) return;
    if (m?.kind !== "symbol" || typeof m.symbol !== "string") return;
    const i = Number(m.tile);
    if (!(i >= 0 && i < 8)) return;
    if (i < tiles.length) tiles[i].setSymbol(m.symbol);
    else {
      k.tiles[i] = checkTile({ ...k.tiles[i], symbol: m.symbol });
      keepPart(key, (now) => (now.tiles[i] = k.tiles[i]));
    }
  });

  /** hidden: into the back cache. words: what a Send still on its way is said with, above the page, where its answer comes. */
  const end = (hidden = false, words = "A Send was on its way when the page was left: its answer shows here.") => {
    if (!hidden) window.removeEventListener("pageshow", back);
    if (ended) return;
    ended = true;
    clearInterval(watch);
    clearInterval(again);
    if (layoutNoteTimer) clearTimeout(layoutNoteTimer);
    off();
    offAccts();
    tileBalances.clear();
    bigSizes?.disconnect();
    gridSizes?.disconnect();
    window.removeEventListener("resize", onResize);
    window.removeEventListener("pagehide", onHide);
    window.removeEventListener(LEAVE, onLeave);
    stopAllL2();
    for (const t of tiles) t.dispose(words);
    tiles = [];
  };
  const onHide = () => end(true);
  // Leaving for another page ends every tile before the page is replaced: nothing it held can be sent after.
  const onLeave = () => end();
  /** Off: the tiles end; the notices stay. */
  function shut() {
    end(false, "A Send was on its way when the screen went off: its answer shows here.");
    offView(body, OFF_WORDS);
  }
  window.addEventListener("resize", onResize);
  window.addEventListener("pagehide", onHide);
  window.addEventListener(LEAVE, onLeave);
  // Brought back by the browser's back button: its tiles were ended at pagehide, so draw them anew.
  const back = (e: PageTransitionEvent) => {
    if (!e.persisted) return;
    window.removeEventListener("pageshow", back);
    if (ended && root.isConnected) void daytradePage(root);
  };
  window.addEventListener("pageshow", back);
  const watch = setInterval(() => {
    if (!root.isConnected) end();
    else if (bigWaits) refitBig();
    else if (gridWaits) refitGrid(true);
  }, 2000);
  const again = setInterval(() => {
    if (!root.isConnected) end();
    else void host.again();
  }, 60_000);
}
