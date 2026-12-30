import { h, clear, fold } from "./ui";
import { icon } from "./rail";
import { level2Panel } from "./panels/level2";
import { newsPanel, watchPanel } from "./pages/workspace";
import { breakingSwitch } from "./breaking";
import { newsTickerStrip, stopNewsTicker, tickerSwitch } from "./ticker";
import { placeDrawer } from "./drawerroom";
import { AREA_LINKS, placeUnder, type AreaLink } from "./layouts";
import { linkChip, linkMenu, paintLinkChip } from "./linkmenu";
import { bus, lastLinkSymbol, LINK_BUS, LINKED, openWindow, PANELS, params, rememberLinkSymbol, symbolParam, WINDOW_ID, withParams } from "./windows";

/** Level 2, List and News from the rail's foot: one at a time at the left, the page beside it. Kept open until closed by hand. */
export type DrawerKey = "level2" | "list" | "news";
const NAMES: Record<DrawerKey, string> = { level2: "Level 2", list: "List", news: "News" };
const KEY = "jz.drawer";
const WIDTH_KEY = "jz.drawer.w";
const WIDTH = 348;
/** What the page beside it keeps at least. */
const PAGE_MIN = 480;

interface Drawn {
  key: DrawerKey;
  el: HTMLElement;
  follow(symbol: string): void;
  href(): string;
  stop(): void;
}

const box = h("aside", { class: "drawer" });
const edge = h("div", { class: "drawer-edge", title: "Drag to resize (double-click to reset)" });
let width = WIDTH;
try {
  width = Number(localStorage.getItem(WIDTH_KEY)) || WIDTH;
} catch {
}
/** As wide as it was dragged, where the window has the room. */
function fitWidth(px = width): number {
  const w = Math.round(Math.max(300, Math.min(px, 720, innerWidth - 90 - PAGE_MIN)));
  document.documentElement.style.setProperty("--drawer-w", `${w}px`);
  return w;
}
function keepWidth(px: number) {
  width = px;
  try {
    localStorage.setItem(WIDTH_KEY, String(px));
  } catch {
  }
}
edge.addEventListener("dblclick", () => keepWidth(fitWidth(WIDTH)));
edge.addEventListener("pointerdown", (e) => {
  if (e.button) return;
  e.preventDefault();
  const from = box.getBoundingClientRect().width;
  let to = from;
  edge.classList.add("on");
  const move = (m: PointerEvent) => (to = fitWidth(from + m.clientX - e.clientX));
  const end = (done: boolean) => {
    window.removeEventListener("pointermove", move);
    window.removeEventListener("pointerup", up);
    window.removeEventListener("pointercancel", lost);
    edge.classList.remove("on");
    if (done && to !== from) keepWidth(to);
    else fitWidth();
  };
  const up = () => end(true);
  const lost = () => end(false);
  window.addEventListener("pointermove", move);
  window.addEventListener("pointerup", up);
  window.addEventListener("pointercancel", lost);
});
let now: Drawn | null = null;
let pick: (symbol: string) => void = () => {};

const kept = (): DrawerKey | null => {
  try {
    const k = localStorage.getItem(KEY);
    return k && k in NAMES ? (k as DrawerKey) : null;
  } catch {
    return null;
  }
};
const keep = (k: DrawerKey | null) => {
  try {
    if (k) localStorage.setItem(KEY, k);
    else localStorage.removeItem(KEY);
  } catch {
  }
};

const onDesk = () => location.pathname === "/";
/** What the main screen's chart shows, also from another page. */
const shown = () => (onDesk() ? symbolParam(params().get("symbol")) : null) ?? symbolParam(localStorage.getItem("ws.symbol")) ?? "SPY";

/** The panel's own head, with its tools behind one "⋯", a window of its own and a way out. */
function dress(key: DrawerKey, el: HTMLElement, view: (Node | null)[], away: Node[], state?: () => string | null) {
  const strip = el.querySelector<HTMLElement>(".wp-strip")!;
  const title = strip.querySelector("h2")!;
  title.id = `drawer-${key}`;
  el.setAttribute("aria-labelledby", title.id);
  const own = strip.querySelector(":scope > .fold");
  if (!own) clear(title, NAMES[key]);
  strip.append(
    ...view.filter((v) => v !== null),
    own ?? fold(away, NAMES[key], state).el,
    h("button", { type: "button", class: "mini", title: "Own window", "aria-label": `${NAMES[key]} in its own window`, onclick: () => now && openWindow(now.href()) }, icon("own") as unknown as HTMLElement),
    h("button", { type: "button", class: "mini", title: "Close", "aria-label": `Close ${NAMES[key]}`, onclick: () => openDrawer(null) }, "×"),
  );
}

interface Follows {
  link: AreaLink;
  lock: string | null;
  /** What it last showed, for a drawer that follows nothing. */
  symbol: string | null;
}
const L2_KEY = "jz.drawer.l2";
function l2Follows(): Follows {
  const sym = (v: unknown) => symbolParam(typeof v === "string" ? v : null);
  try {
    const v = JSON.parse(localStorage.getItem(L2_KEY) ?? "{}");
    return { link: AREA_LINKS.includes(v.link) ? v.link : "desk", lock: sym(v.lock), symbol: sym(v.symbol) };
  } catch {
    return { link: "desk", lock: null, symbol: null };
  }
}

/** Level 2 on the main chart's symbol, on a colour's, or locked to one: the same dot as every panel's. */
function level2Drawer(symbol: string): Drawn {
  const at = l2Follows();
  let desk = symbol;
  const due = () => at.lock ?? (at.link === "desk" ? desk : ((at.link === "none" ? null : lastLinkSymbol(at.link)) ?? at.symbol ?? desk));
  const p = level2Panel({ symbol: due, bare: true });
  let menu: HTMLElement | null = null;
  const closeMenu = () => {
    menu?.remove();
    menu = null;
  };
  const chip = linkChip(NAMES.level2, () => {
    if (menu) return closeMenu();
    const set = (to: Partial<Follows>) => {
      closeMenu();
      Object.assign(at, to);
      now();
    };
    menu = linkMenu({ link: at.link, lock: at.lock, symbol: p.symbol(), onLink: (link) => set({ link }), onLock: (lock) => set({ lock }) });
    chip.el.after(menu);
    placeUnder(menu, chip.el);
  });
  const now = () => {
    p.show(due());
    at.symbol = p.symbol();
    paintLinkChip(chip, at.link, at.lock, true);
    try {
      localStorage.setItem(L2_KEY, JSON.stringify(at));
    } catch {
    }
  };
  const linked = (e: Event) => (e as CustomEvent).detail.link === at.link && now();
  const elsewhere = (e: Event) => menu && !menu.contains(e.target as Node) && !chip.el.contains(e.target as Node) && closeMenu();
  const escape = (e: KeyboardEvent) => e.key === "Escape" && closeMenu();
  window.addEventListener(LINKED, linked);
  document.addEventListener("click", elsewhere);
  document.addEventListener("keydown", escape);
  // Another window's pick; this window's own is told by LINKED alone.
  const off = bus(LINK_BUS).on((m) => {
    if (m && m.from !== WINDOW_ID && m.link === at.link && typeof m.symbol === "string") rememberLinkSymbol(m.link, m.symbol);
  });
  dress("level2", p.el, [chip.el], []);
  now();
  return {
    key: "level2",
    el: p.el,
    follow: (s) => {
      desk = s;
      if (at.link === "desk") now();
    },
    href: () => withParams(PANELS.level2.path, "", { symbol: p.symbol(), link: at.link === "desk" ? null : at.link, symlock: at.lock }),
    stop: () => {
      closeMenu();
      off();
      window.removeEventListener(LINKED, linked);
      document.removeEventListener("click", elsewhere);
      document.removeEventListener("keydown", escape);
      p.stop();
    },
  };
}

function draw(key: DrawerKey, symbol: string): Drawn {
  if (key === "level2") return level2Drawer(symbol);
  if (key === "list") {
    let sym = symbol;
    const p = watchPanel({ list: null, symbol: () => sym, pick: (s) => pick(s), onList: () => {} });
    const [tabs, lists, mark, ...rest] = [...p.el.querySelector(".wp-strip")!.children].slice(1);
    dress(key, p.el, [lists, mark], [tabs, ...rest], () => {
      const on = tabs.querySelector(".on")?.textContent;
      return on === "Watchlist" ? null : (on ?? null);
    });
    return {
      key,
      el: p.el,
      follow: (s) => {
        sym = s;
        p.redraw();
      },
      href: () => `${PANELS.watchlists.path}?list=${p.listId()}`,
      stop: p.stop,
    };
  }
  const p = newsPanel({ filter: null, symbol, onState: () => {} });
  const tools = [...p.el.querySelector(".wp-strip")!.children].slice(1);
  const lines = [tickerSwitch(), breakingSwitch()];
  dress(key, p.el, [], [...tools, ...lines], () => lines.map((b) => b.dataset.odd).filter(Boolean).join(" · ") || null);
  p.el.querySelector(".wp-body")!.prepend(newsTickerStrip());
  void p.news.refresh();
  return {
    key,
    el: p.el,
    // All news stays all news; one symbol's follows the chart.
    follow: (s) => void (p.news.state().symbol && p.news.setSymbol(s)),
    href: () => PANELS.news.path + (p.news.state().symbol ? `?symbol=${encodeURIComponent(p.news.state().symbol!)}` : ""),
    stop: () => {
      p.news.stop();
      stopNewsTicker();
    },
  };
}

/** Stops what the drawer reads; it opens again with the next page that has a rail. */
export function restDrawer() {
  now?.stop();
  now = null;
  clear(box);
  box.remove();
}

export function openDrawer(key: DrawerKey | null, symbol = shown()) {
  keep(key);
  const rail = document.querySelector(".rail");
  if (now?.key !== key || !key) restDrawer();
  if (key && rail) {
    if (now) now.follow(symbol);
    else {
      now = draw(key, symbol);
      clear(box, now.el, edge);
      box.setAttribute("aria-label", NAMES[key]);
    }
    fitWidth();
    if (!box.isConnected) rail.after(box);
  }
  for (const b of document.querySelectorAll<HTMLElement>("[data-drawer]")) b.setAttribute("aria-pressed", String(b.dataset.drawer === key));
  placeDrawer();
}

/** One symbol's headlines in the drawer, or everyone's. */
export function newsDrawer(symbol: string | null) {
  openDrawer("news", symbol ?? shown());
  if (!symbol) document.querySelector<HTMLElement>('.drawer [data-filter="all"]')?.click();
}

/** The rail's buttons. `onPick` is what the command box does with a symbol. */
export function drawerButtons(onPick: (symbol: string) => void): HTMLElement[] {
  pick = onPick;
  return (Object.keys(NAMES) as DrawerKey[]).map((k) =>
    h("button", { type: "button", class: "rail-a", "data-drawer": k, "aria-pressed": "false", onclick: () => openDrawer(now?.key === k ? null : k) }, icon(k) as unknown as HTMLElement, NAMES[k]),
  );
}

/** After a page is drawn: what was open is open again. */
export const keepDrawer = () => openDrawer(kept());

if (typeof window !== "undefined") {
  window.addEventListener("station:shown", (e) => now?.follow(String((e as CustomEvent).detail)));
  window.addEventListener("resize", () => {
    if (box.isConnected) fitWidth();
    placeDrawer();
  });
}
