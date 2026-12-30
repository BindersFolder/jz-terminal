import { h, clear, fold } from "./ui";
import { icon } from "./rail";
import { oddWords } from "./topmore";
import { SYMBOL_RE } from "./command";
import type { ChartState, ChartType, Ind, Source } from "./chart";
import { RANGES, type Range, type Size } from "./chartdata";
import { decodeCompactSettings, encodeCompactSettings } from "./chartsettings";

export const PANELS = {
  chart: { path: "/w/chart", area: "chart", name: "Chart", size: [1200, 800] },
  watchlists: { path: "/w/watchlists", area: "watch", name: "Watchlist", size: [380, 800] },
  books: { path: "/w/books", area: "books", name: "Books", size: [520, 700] },
  orders: { path: "/w/orders", area: "orders", name: "Orders and positions", size: [960, 600] },
  news: { path: "/w/news", area: "news", name: "News", size: [520, 900] },
  askj: { path: "/w/askj", area: "claude", name: "ASKJ", size: [520, 900] },
  level2: { path: "/w/level2", area: "level2", name: "Level 2 & Tape", size: [440, 760] },
  trade: { path: "/w/trade", area: "trade", name: "Quick Trade", size: [420, 760] },
} as const;
export type PanelKey = keyof typeof PANELS;
export const PANEL_KEYS = Object.keys(PANELS) as PanelKey[];

export function panelOf(path: string): PanelKey | null {
  return PANEL_KEYS.find((k) => PANELS[k].path === path) ?? null;
}

type Place = { pathname: string; search: string };

/** The desk's windows beside Trade, which is the main window itself. The Mac app knows them by the same addresses. */
export const DESK = {
  find: { name: "Find", href: "/w/find", size: [1100, 1300] },
  read: { name: "Read", href: "/?layout=READ&w=1", size: [1100, 1300] },
  money: { name: "Money", href: "/w/money", size: [1200, 760] },
} as const;
export type DeskKey = keyof typeof DESK;
export const DESK_KEYS = Object.keys(DESK) as DeskKey[];
/** The links of the stocks on the desk, and the one the order window follows. */
export const STOCK_LINKS = ["2", "3", "4", "5", "1"] as const;
/** Day trade's three stocks, by the color of their dots. */
export const DAY_LINKS = ["2", "3", "4"] as const;
/** Said in this window: a stock for one of Day trade's three. */
export const SET_STOCK = "station:set-stock";
/** Day trade as Trade's own panels; its older tiles are at "?tiles=1". */
export const dayDesk = (loc: Place = location): boolean => loc.pathname === "/daytrade" && new URLSearchParams(loc.search).get("tiles") !== "1";
export const ORDER_LINK = "6";
export const TICKER_PATH = "/w/ticker";
/** The order window has the stock of the stock window pressed last. */
export const stockWindow = (loc: Place = location): boolean => {
  const q = new URLSearchParams(loc.search);
  return loc.pathname === "/" && q.get("w") === "1" && /^STOCK\b/i.test(q.get("layout") ?? "");
};
export const orderWindow = (loc: Place = location): boolean => {
  const q = new URLSearchParams(loc.search);
  return loc.pathname === "/" && q.get("w") === "1" && /^ORDER$/i.test(q.get("layout") ?? "");
};
/** These windows keep their own columns down to this width. */
export const FIT_FROM = 560;
export const fitWindow = (): boolean => stockWindow() || orderWindow();
const LAST_STOCK = "jz.stock.link";
/** The stock window pressed last, by its link: where a headline's stock opens. */
export const lastStockLink = (): string => STOCK_LINKS.find((l) => l === localStorage.getItem(LAST_STOCK)) ?? STOCK_LINKS[0];
export function toOrderWindow(link: string, symbol: string | null) {
  if (!symbol || !(stockWindow() || dayDesk())) return;
  try {
    if (STOCK_LINKS.some((l) => l === link)) localStorage.setItem(LAST_STOCK, link);
  } catch {
    // kept in this browser only
  }
  rememberLinkSymbol(ORDER_LINK, symbol);
  bus("jz.link").post({ from: WINDOW_ID, link: ORDER_LINK, symbol });
}
/** The orders and the profit and loss of every account, in a window of their own. */
export const PNL_PATH = "/w/orders?with=pnl";
/** The desk's windows follow one symbol on this link. */
export const DESK_LINK: Link = "1";

export function deskKey(loc: Place = location): DeskKey | null {
  const q = new URLSearchParams(loc.search);
  if (loc.pathname === "/" && q.get("w") === "1" && q.get("layout")?.toUpperCase() === "READ") return "read";
  return DESK_KEYS.find((k) => DESK[k].href === loc.pathname) ?? null;
}

export function windowMode(loc: Place = location): boolean {
  return panelOf(loc.pathname) !== null || loc.pathname === TICKER_PATH || deskKey(loc) !== null || new URLSearchParams(loc.search).get("w") === "1";
}

export const params = (): URLSearchParams => new URLSearchParams(location.search);

export function withParams(path: string, search: string, change: Record<string, string | null | undefined>): string {
  const q = new URLSearchParams(search);
  for (const [k, v] of Object.entries(change)) {
    if (v === undefined) continue;
    if (v === null || v === "") q.delete(k);
    else q.set(k, v);
  }
  const s = q.toString();
  return s ? `${path}?${s}` : path;
}

export function setParams(change: Record<string, string | null | undefined>) {
  const next = withParams(location.pathname, location.search, change);
  if (next !== location.pathname + location.search) history.replaceState(history.state, "", next);
  if (change.symbol && deskKey() === "read") setTitle(`${change.symbol} · ${DESK.read.name}`);
}

export function symbolParam(v: string | null): string | null {
  const s = (v ?? "").trim().toUpperCase();
  return SYMBOL_RE.test(s) ? s : null;
}

export function windowHref(href: string): string {
  const u = new URL(href, location.origin);
  if (panelOf(u.pathname) || deskKey(u)) return u.pathname + u.search;
  return withParams(u.pathname, u.search, { w: "1" });
}

/** The Holdings window's size, kept in this browser by the window itself. */
export const HOLDINGS_SIZE = "daytrade.holdings.size";
const HOLDINGS_DEFAULT = [620, 640] as const;

export function keptSize(): readonly [number, number] {
  try {
    const v = JSON.parse(localStorage.getItem(HOLDINGS_SIZE) ?? "null");
    const ok = (x: unknown, lo: number, hi: number) => typeof x === "number" && Number.isFinite(x) && x >= lo && x <= hi;
    if (ok(v?.w, 300, 4000) && ok(v?.h, 200, 3000)) return [Math.round(v.w), Math.round(v.h)];
  } catch {
    // kept in this browser only
  }
  return HOLDINGS_DEFAULT;
}

function sizeFor(path: string, layout = "", pnl = false): readonly [number, number] {
  if (pnl) return [960, 760];
  if (path === TICKER_PATH) return [1600, 190];
  if (/^STOCK\b/i.test(layout)) return [850, 1240];
  if (/^ORDER$/i.test(layout)) return [760, 780];
  const k = panelOf(path);
  if (k) return PANELS[k].size;
  if (path === "/ticket" || path === "/schwab-ticket") return [720, 900];
  if (path === "/holdings") return keptSize();
  return [1200, 900];
}

// window.open returning null (Mac app) is not treated as blocked.
export function openWindow(href: string, originWorkspaceId?: string): void {
  const url = windowHref(href);
  const u = new URL(url, location.origin);
  let wsId: string | undefined;
  if (panelOf(u.pathname)) {
    wsId =
      originWorkspaceId ??
      (typeof document !== "undefined" ? document.querySelector<HTMLElement>("[data-workspace-id]")?.dataset.workspaceId : undefined);
  }
  const [w, ht] = sizeFor(u.pathname, u.searchParams.get("layout") ?? "", u.searchParams.get("with") === "pnl");
  const win = window.open(url, "_blank", `popup,width=${w},height=${ht}`);
  if (wsId && win && typeof win === "object") {
    const handoffId = randomDockId();
    const expectedName = `${DOCK_HANDOFF_PREFIX}${handoffId}`;
    try {
      win.name = expectedName;
      if (win.name === expectedName) {
        recordDockOrigin(handoffId, u.pathname + u.search, wsId);
      }
    } catch {
    }
  }
}

let head: (WindowHead & { name: HTMLElement; about: HTMLElement }) | null = null;
/** The head of this window; none in the main page. */
export const openHead = (): WindowHead | null => (head?.el.isConnected ? head : null);

/** "NVDA 1D · Chart": the window's name is the last part, what it is about stands before it. */
export function setTitle(words: string) {
  document.title = words ? `${words} · JZ Terminal` : "JZ Terminal";
  if (!head) return;
  const at = words.lastIndexOf(" · ");
  clear(head.name, words.slice(at < 0 ? 0 : at + 3));
  clear(head.about, at < 0 ? null : words.slice(0, at));
}

/** What a page in a window of its own needs of its head. */
export type WindowPlace = Pick<WindowHead, "more">;

export interface WindowHead {
  el: HTMLElement;
  /** The link mark's place, before what the window is about. */
  link: HTMLElement;
  /** What stays in view at the right. */
  extra: HTMLElement;
  /** Puts parts behind the "⋯", which stands there once it holds something. */
  more: (...parts: HTMLElement[]) => void;
}

/** One quiet line: the name, the link mark with the symbol, Notices and "⋯". `mid` stands between them. */
export function windowHead(words: string, real: boolean, ...mid: HTMLElement[]): WindowHead {
  const name = h("h1", { class: real ? "win-name win-real" : "win-name" });
  const about = h("span", { class: "win-about" });
  const link = h("span", { class: "win-link" });
  const extra = h("span", { class: "win-extra" });
  const folded = h("span", { class: "win-folded" });
  const dots = fold([folded], "This window", () => oddWords([folded]));
  dots.el.hidden = true;
  const el = h("header", { class: "win-top" }, name, link, about, ...mid, extra, dots.el);
  const more = (...parts: HTMLElement[]) => {
    folded.append(...parts);
    dots.el.hidden = false;
  };
  head = { el, link, extra, more, name, about };
  setTitle(words);
  return head;
}

const TYPES_OK = ["candles", "hollow", "volcandles", "bars", "highlow", "line", "area", "baseline", "columns", "heikin"];
const INDS_OK = ["volume", "vwap", "ema9", "ema20", "ema200", "ma20", "ma50", "ma200", "bb", "rsi", "macd", "sessions"];

export function chartStateOf(q: URLSearchParams): Partial<ChartState> {
  const s: Partial<ChartState> = {};
  const src = q.get("src");
  if (src === "ibkr" || src === "schwab") s.source = src as Source;
  const range = q.get("range") as Range | null;
  const size = q.get("size");
  if (range && RANGES.includes(range) && size) {
    s.range = range;
    s.size = size as Size;
  }
  const type = q.get("type");
  if (type && TYPES_OK.includes(type)) s.type = type as ChartType;
  const ind = q.get("ind");
  if (ind !== null) {
    const list = ind.split(",").filter((x) => x);
    if (list.every((x) => INDS_OK.includes(x))) s.inds = list as Ind[];
  }
  const ext = q.get("ext");
  if (ext === "1" || ext === "0") s.ext = ext === "1";
  const cs = decodeCompactSettings(q.get("cs"));
  if (cs) s.settings = cs;
  return s;
}

export function chartParams(s: ChartState): Record<string, string | null> {
  const cs = encodeCompactSettings(s.settings);
  return { src: null, range: s.range, size: s.size, type: s.type, ind: s.inds.join(","), ext: s.ext ? "1" : "0", cs: cs || null };
}

export interface Bus {
  post(m: unknown): void;
  on(fn: (m: any) => void): () => void;
}
type Factory = (name: string) => Bus;
const buses = new Map<string, Bus>();
let factory: Factory = realBus;

export function setBusFactory(f: Factory | null) {
  factory = f ?? realBus;
  buses.clear();
  pendingDockOrigins.length = 0;
}

export function bus(name: string): Bus {
  let b = buses.get(name);
  if (!b) {
    b = factory(name);
    buses.set(name, b);
  }
  return b;
}

function realBus(name: string): Bus {
  const fns = new Set<(m: any) => void>();
  const out = (m: any) => fns.forEach((f) => f(m));
  if (typeof BroadcastChannel !== "undefined") {
    const ch = new BroadcastChannel(name);
    (ch as any).unref?.();
    ch.onmessage = (e) => out(e.data);
    return { post: (m) => ch.postMessage(m), on: (fn) => (fns.add(fn), () => fns.delete(fn)) };
  }
  const key = `bus.${name}`;
  window.addEventListener("storage", (e) => {
    if (e.key !== key || !e.newValue) return;
    try {
      out(JSON.parse(e.newValue).m);
    } catch {
    }
  });
  return {
    post: (m) => {
      try {
        localStorage.setItem(key, JSON.stringify({ m, n: Math.random() }));
      } catch {
      }
    },
    on: (fn) => (fns.add(fn), () => fns.delete(fn)),
  };
}

export const WINDOW_ID = Math.random().toString(36).slice(2);

export type Link = "none" | "1" | "2" | "3" | "4" | "5" | "6";
export const LINKS: Link[] = ["none", "1", "2", "3", "4", "5", "6"];
export const LINK_COLOR: Record<Link, string> = {
  none: "transparent",
  "1": "var(--dim)",
  "2": "#3b82f6",
  "3": "#22c55e",
  "4": "#ef4444",
  "5": "#a855f7",
  "6": "#06b6d4",
};
export const LINK_NAME: Record<Link, string> = {
  none: "Unlinked",
  "1": "Grey",
  "2": "Blue",
  "3": "Green",
  "4": "Red",
  "5": "Purple",
  "6": "Cyan",
};
/** Two links of a chain. */
/** Said in this window: its page follows the desk's symbol from here on. */
export const JOIN_DESK = "station:join-desk";
/** Said in this window: a symbol was picked on a link, here or in another window. */
export const LINKED = "station:linked";
export const LINK_BUS = "jz.link";
const LINK_LAST_KEY = "jz.link.last.v1";

/** Tells every window on the link which symbol was picked. */
export function shareSymbol(link: Link, symbol: string) {
  if (link === "none") return;
  rememberLinkSymbol(link, symbol);
  bus(LINK_BUS).post({ from: WINDOW_ID, link, symbol });
}

export function rememberLinkSymbol(link: string, symbol: string) {
  if (!link || link === "none" || link === "desk") return;
  const sym = symbolParam(symbol);
  if (!sym) return;
  try {
    const cur = JSON.parse(localStorage.getItem(LINK_LAST_KEY) ?? "{}") as Record<string, string>;
    cur[link] = sym;
    localStorage.setItem(LINK_LAST_KEY, JSON.stringify(cur));
  } catch {
  }
  window.dispatchEvent(new CustomEvent(LINKED, { detail: { link, symbol: sym } }));
}

export function lastLinkSymbol(link: string): string | null {
  if (!link || link === "none" || link === "desk") return null;
  try {
    const cur = JSON.parse(localStorage.getItem(LINK_LAST_KEY) ?? "{}") as Record<string, unknown>;
    const raw = cur?.[link];
    return typeof raw === "string" ? symbolParam(raw) : null;
  } catch {
    return null;
  }
}
export const DOCK_BUS = "jz.dock";
export const DOCK_COMMIT_MS = 1_500;
export const DOCK_TTL_MS = 2_000;
export const DOCK_COMMITTED_CAP = 50;
export const DOCK_MISSING_ORIGIN_WORDS = "Could not dock back: open the F1 workspace this came from";
export const DOCK_NO_LOCKS_WORDS = "Dock back needs a newer browser";
export const DOCK_HANDOFF_PREFIX = "jz.dock.handoff:";
const DOCK_ORIGIN_KEY = "jz.dock.origin";
export const DOCK_ORIGIN_HANDOFF_MS = 15_000;
export const DOCK_ORIGIN_MAX = 16;
const pendingDockOrigins: DockOriginEntry[] = [];

export function randomDockId(): string {
  if (typeof crypto !== "undefined" && typeof crypto.randomUUID === "function") {
    return crypto.randomUUID();
  }
  if (typeof crypto !== "undefined" && typeof crypto.getRandomValues === "function") {
    const bytes = new Uint8Array(16);
    crypto.getRandomValues(bytes);
    return Array.from(bytes, (b) => b.toString(16).padStart(2, "0")).join("");
  }
  return `${Date.now().toString(36)}-${Math.random().toString(36).slice(2)}-${Math.random().toString(36).slice(2)}`;
}

type DockOriginEntry = { id: string; url: string; workspaceId: string; ts: number };

function isOriginEntry(e: unknown, now: number): e is DockOriginEntry {
  if (!e || typeof e !== "object") return false;
  const x = e as Record<string, unknown>;
  return (
    typeof x.id === "string" &&
    x.id.length >= 8 &&
    x.id.length <= 128 &&
    typeof x.url === "string" &&
    typeof x.workspaceId === "string" &&
    Boolean(x.workspaceId) &&
    typeof x.ts === "number" &&
    Number.isFinite(x.ts) &&
    now - x.ts >= -DOCK_TTL_MS &&
    now - x.ts <= DOCK_ORIGIN_HANDOFF_MS
  );
}

function readOriginList(now: number): DockOriginEntry[] {
  try {
    const raw = JSON.parse(localStorage.getItem(DOCK_ORIGIN_KEY) ?? "null");
    if (Array.isArray(raw)) {
      return raw.filter((e): e is DockOriginEntry => isOriginEntry(e, now));
    }
  } catch {
  }
  return pendingDockOrigins.filter((e) => isOriginEntry(e, now));
}

function writeOriginList(entries: DockOriginEntry[]) {
  const trimmed = entries.slice(-DOCK_ORIGIN_MAX);
  pendingDockOrigins.length = 0;
  pendingDockOrigins.push(...trimmed);
  try {
    if (trimmed.length) localStorage.setItem(DOCK_ORIGIN_KEY, JSON.stringify(trimmed));
    else localStorage.removeItem(DOCK_ORIGIN_KEY);
  } catch {
  }
}

export function recordDockOrigin(id: string, url: string, workspaceId: string, now = Date.now()) {
  if (!id || !workspaceId) return;
  const list = readOriginList(now);
  list.push({ id, url, workspaceId, ts: now });
  writeOriginList(list);
}

export function consumeDockOrigin(url: string, now = Date.now(), handoffWindowName?: string): string | null {
  const st = typeof history !== "undefined" && history.state && typeof history.state === "object" ? (history.state as Record<string, unknown>) : null;
  if (typeof st?.dockOrigin === "string" && st.dockOrigin) return st.dockOrigin;
  const rawName = handoffWindowName ?? (typeof window !== "undefined" && typeof window.name === "string" ? window.name : "");
  if (!rawName.startsWith(DOCK_HANDOFF_PREFIX)) return null;
  const handoffId = rawName.slice(DOCK_HANDOFF_PREFIX.length);
  if (handoffWindowName === undefined && typeof window !== "undefined") {
    try {
      window.name = "";
    } catch {
    }
  }
  if (handoffId.length < 8 || handoffId.length > 128) return null;
  const list = readOriginList(now);
  const idx = list.findIndex((e) => e.id === handoffId && e.url === url);
  if (idx < 0) {
    writeOriginList(list);
    return null;
  }
  const [picked] = list.splice(idx, 1);
  writeOriginList(list);
  return picked.workspaceId;
}

export function hasDockLocks(): boolean {
  const locks = typeof navigator !== "undefined" ? (navigator as any).locks : undefined;
  return Boolean(locks && typeof locks.request === "function");
}

export function claimDockRequest(reqId: string, holdMs = DOCK_TTL_MS + 250): Promise<boolean> {
  if (!hasDockLocks()) return Promise.resolve(false);
  const locks = (navigator as any).locks;
  return new Promise<boolean>((resolve) => {
    let settled = false;
    const finish = (ok: boolean) => {
      if (settled) return;
      settled = true;
      resolve(ok);
    };
    Promise.resolve(
      locks.request(`jz.dock.claim:${reqId}`, { ifAvailable: true }, (lock: unknown) => {
        if (!lock) {
          finish(false);
          return;
        }
        finish(true);
        return new Promise<void>((release) => {
          const t = setTimeout(release, holdMs);
          (t as any).unref?.();
        });
      }),
    ).catch(() => finish(false));
  });
}

export function linkParam(v: string | null, fallback: Link): Link {
  return LINKS.includes(v as Link) ? (v as Link) : fallback;
}

export interface LinkControl {
  dot: HTMLElement;
  wrap: HTMLElement;
  link(): Link;
  setLink(l: Link): void;
  share(symbol: string): void;
  stop(): void;
}

export function linkControl(o: {
  initial: Link;
  onSymbol: (s: string) => void;
  onChange?: (l: Link) => void;
  symbolLock?: {
    get: () => string | null;
    current: () => string;
    set: (sym: string | null) => void;
  };
}): LinkControl {
  let link = o.initial;
  let off: (() => void) | null = null;
  let pop: HTMLElement | null = null;
  const word = h("span", {});
  const lockBadge = h("span", { class: "wp-symlock-badge", hidden: true });
  const chain = icon("link");
  const dot = h("button", { type: "button", class: "mini link-dot", "aria-haspopup": "menu" }, chain, word) as HTMLButtonElement;
  const wrap = h("span", { class: "link-ctl-wrap" }, lockBadge, dot);

  function closePop() {
    if (pop) {
      pop.remove();
      pop = null;
    }
  }

  function paintLockBadge() {
    const lockedSym = o.symbolLock?.get() ?? null;
    lockBadge.hidden = !lockedSym;
    lockBadge.textContent = lockedSym ? `🔒 ${lockedSym}` : "";
    wrap.classList.toggle("is-sym-locked", Boolean(lockedSym));
  }

  function paint() {
    chain.style.color = link === "none" ? "" : LINK_COLOR[link];
    dot.classList.toggle("none", link === "none");
    // The first group is the usual one: the chain alone says it.
    clear(word, h("span", { class: "sr" }, "LINK "), h("span", { class: link === "1" ? "sr" : "" }, link === "none" ? "—" : link));
    const say = link === "none" ? "Not linked: this window follows no other." : `Link ${link} (${LINK_NAME[link]}): windows on ${LINK_NAME[link]} follow each other's symbol.`;
    dot.title = `${say} Press to choose another${o.symbolLock ? " or to lock the symbol" : ""}.`;
    dot.setAttribute("aria-label", dot.title);
    paintLockBadge();
  }

  function listen() {
    off?.();
    off = null;
    if (link === "none") return;
    off = bus(LINK_BUS).on((m) => {
      if (!m || m.from === WINDOW_ID || m.link !== link) return;
      const s = symbolParam(typeof m.symbol === "string" ? m.symbol : null);
      if (!s) return;
      rememberLinkSymbol(link, s);
      if (o.symbolLock?.get()) return;
      o.onSymbol(s);
    });
  }

  function setLink(next: Link, follow = true) {
    if (next === link) return;
    link = next;
    paint();
    listen();
    o.onChange?.(link);
    if (follow && link !== "none" && !o.symbolLock?.get()) {
      const remembered = lastLinkSymbol(link);
      if (remembered) o.onSymbol(remembered);
    }
  }

  // The page's own link joins the desk; a panel's stays as it is.
  const onJoin = () => wrap.isConnected && !wrap.closest(".wpanel") && setLink(DESK_LINK, false);
  window.addEventListener(JOIN_DESK, onJoin);

  dot.addEventListener("click", (e) => {
    e.stopPropagation();
    if (pop) {
      closePop();
      return;
    }
    const lockedSym = o.symbolLock?.get() ?? null;
    const curSym = symbolParam(o.symbolLock?.current() ?? "") ?? "";
    const symInp = h("input", {
      type: "text",
      class: "wp-symlock-in",
      placeholder: curSym || "SYMBOL",
      value: lockedSym ?? "",
      "aria-label": "Lock window to symbol",
    }) as HTMLInputElement;
    const lockForm = o.symbolLock
      ? h(
          "div",
          { class: "wp-symlock-sec" },
          h("span", { class: "label" }, "Lock symbol"),
          lockedSym
            ? h(
                "button",
                {
                  type: "button",
                  class: "mini on",
                  onclick: () => {
                    o.symbolLock!.set(null);
                    paintLockBadge();
                    closePop();
                  },
                },
                `🔓 Unlock ${lockedSym}`,
              )
            : curSym
              ? h(
                  "button",
                  {
                    type: "button",
                    class: "mini",
                    onclick: () => {
                      o.symbolLock!.set(curSym);
                      paintLockBadge();
                      closePop();
                    },
                  },
                  `🔒 Pin ${curSym}`,
                )
              : null,
          h(
            "form",
            {
              class: "wp-symlock-form",
              onsubmit: (ev: Event) => {
                ev.preventDefault();
                const clean = symbolParam(symInp.value);
                if (!clean) return;
                o.symbolLock!.set(clean);
                paintLockBadge();
                closePop();
              },
            },
            symInp,
            h("button", { type: "submit", class: "mini" }, "Lock"),
          ),
        )
      : null;

    pop = h(
      "div",
      { class: "wp-pop wp-link-pop", role: "menu" },
      h("span", { class: "label" }, "Color sync group"),
      h(
        "div",
        { class: "wp-link-dots" },
        ...LINKS.map((k) =>
          h(
            "button",
            {
              type: "button",
              class: `mini wp-link-dot-btn${link === k ? " on" : ""}`,
              role: "menuitemradio",
              "aria-checked": String(link === k),
              title: k === "none" ? "Unlinked" : `${LINK_NAME[k]} (${k})`,
              onclick: () => {
                setLink(k);
                closePop();
              },
            },
            h("span", { class: `ld-sq${k === "none" ? " none" : ""}`, style: `background:${LINK_COLOR[k]}`, "aria-hidden": "true" }),
            h("span", {}, k === "none" ? "None" : `${LINK_NAME[k]}`),
          ),
        ),
      ),
      lockForm,
    );
    const r = dot.getBoundingClientRect();
    pop.style.top = `${Math.round(r.bottom + 2)}px`;
    pop.style.left = `${Math.max(4, Math.min(Math.round(r.left), window.innerWidth - 230))}px`;
    // Inside a "⋯" it opens above that, and a press in it is no press elsewhere.
    (wrap.closest(".fold-pop") ?? document.body).append(pop);
  });

  const onDocClick = (e: Event) => {
    if (pop && !pop.contains(e.target as Node) && !wrap.contains(e.target as Node)) closePop();
  };
  document.addEventListener("click", onDocClick);

  paint();
  listen();
  return {
    dot,
    wrap,
    link: () => link,
    setLink,
    share: (symbol) => shareSymbol(link, symbol),
    stop: () => {
      off?.();
      off = null;
      closePop();
      if (typeof document === "undefined") return;
      document.removeEventListener("click", onDocClick);
      window.removeEventListener(JOIN_DESK, onJoin);
    },
  };
}

export function popOut(href: () => string, what: string, originWorkspaceId?: string): HTMLElement {
  return h(
    "button",
    {
      type: "button",
      class: "mini pop-out",
      title: "Open in its own window",
      "aria-label": `Open ${what} in its own window`,
      onclick: () => openWindow(href(), originWorkspaceId),
    },
    "⧉",
  );
}
