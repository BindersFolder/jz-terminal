import "./phone.css";
import "./askj.css";
import { get } from "../api";
import { askjPage } from "../pages/askj";
import { signalCount } from "../bots";
import { breakingLine } from "../breaking";
import { leftOrders } from "../leftorder";
import { moneyStrip } from "../money";
import { pageFor } from "../nav";
import { noticeCount, phoneNotices } from "../notices";
import type { LiveNewsItem } from "../newsstream";
import { LEAVE } from "../orderreq";
import { isReplayInitialSafe } from "../replay/shell";
import { clear, h } from "../ui";
import type { Side } from "../daytrade/tile";
import { accountsView } from "./accounts";
import { load, phoneBar, phoneHead, tell } from "./install";
import { leavePhone, phoneAddress, phonePath, tabOf, TABS, type TabKey } from "./mode";
import { moreView } from "./more";
import { scanView } from "./scan";
import { pickSymbol, tradeView } from "./trade";
import { SYMBOL_RE, type PhoneDo, type PhoneView } from "./views";
import { welcome } from "./welcome";

const ICONS: Record<TabKey, string> = {
  trade: "M5 4v3M5 15v5M12 3v5M12 17v3M19 6v3M19 16v4M3 7h4v8H3zM10 8h4v9h-4zM17 9h4v7h-4z",
  scan: "M18 11a7 7 0 1 1-14 0 7 7 0 0 1 14 0ZM16 16l5 5",
  accounts: "M3 6h18v13H3zM3 10h18M15 15h3",
  askj: "M12 3a6 6 0 0 0-3.5 10.9V17h7v-3.1A6 6 0 0 0 12 3ZM9.5 20h5",
  more: "M5 12h.01M12 12h.01M19 12h.01",
};

function icon(d: string): SVGElement {
  const NS = "http://www.w3.org/2000/svg";
  const svg = document.createElementNS(NS, "svg");
  svg.setAttribute("viewBox", "0 0 24 24");
  svg.setAttribute("aria-hidden", "true");
  const p = document.createElementNS(NS, "path");
  p.setAttribute("d", d);
  svg.append(p);
  return svg;
}

const VIEWS: Partial<Record<TabKey, PhoneView>> = { scan: scanView, accounts: accountsView, more: moreView };

/** Reads the accounts on every tab, unseen, so a holding or a balance is never an old one. */
const money = h("div", { hidden: true });

let endView: (() => void) | null = null;
let openSide: Side | undefined;
/** Draws the Trade tab anew: it ended when the page was put away. */
let tradeAgain: (() => void) | null = null;

// The page left: its view ends before anything replaces it.
window.addEventListener(LEAVE, () => {
  endView?.();
  endView = null;
  tradeAgain = null;
});
window.addEventListener("pageshow", (e) => {
  if ((e as PageTransitionEvent).persisted) tradeAgain?.();
});

export interface PhoneShell {
  go: (path: string) => void;
  logout: () => void | Promise<string | null>;
  /** The full layout's pages, drawn here under a back button. */
  pages: Record<string, (el: HTMLElement) => unknown>;
}

export function phoneShell(app: HTMLElement, o: PhoneShell): void {
  const to: PhoneDo = {
    go: (path) => o.go(phonePath(path)),
    trade: (symbol, side) => {
      // The Trade tab keeps its symbol when one is refused: the order sheet must not open for that one.
      if (!SYMBOL_RE.test(symbol.trim().toUpperCase())) return;
      pickSymbol(symbol);
      openSide = side;
      o.go("/phone");
    },
    logout: o.logout,
    full: () => load("/", leavePhone),
  };
  const at = location.pathname + location.search;
  if (phoneAddress(at) !== at) history.replaceState(history.state, "", phoneAddress(at));
  const asked = new URLSearchParams(location.search).get("symbol")?.toUpperCase() ?? "";
  const path = location.pathname;
  const tab = tabOf(path);
  const own = TABS.some((t) => t.path === path);
  const opens = SYMBOL_RE.test(asked);
  if (tab === "trade" && asked) {
    if (opens) pickSymbol(asked);
    history.replaceState(history.state, "", "/phone");
  }
  document.documentElement.classList.add("phone");
  phoneHead();
  app.className = "phone-app";
  const main = h("main", { id: "page", class: own ? `ph-page ph-${tab}` : "ph-page ph-full pg" });
  const nav = h(
    "nav",
    { class: "ph-nav", "aria-label": "Pages" },
    ...TABS.map((t) => {
      const b = h("button", { type: "button", "data-tab": t.key, onclick: () => (t.path === location.pathname ? undefined : o.go(t.path)) }, t.name);
      if (t.key === tab) b.setAttribute("aria-current", "page");
      b.prepend(icon(ICONS[t.key]));
      if (t.key === "more") b.append(noticeCount());
      if (t.key === "askj") b.append(signalCount());
      return b;
    }),
  );
  const page = own ? null : pageFor(path);
  const up = TABS.find((t) => t.key === tab)!;
  const head = page ? h("header", { class: "ph-back" }, h("button", { type: "button", onclick: () => o.go(up.path) }, `‹ ${up.name}`), h("b", {}, page.name)) : null;
  const safe = isReplayInitialSafe(page?.path ?? "", location.search);
  window.dispatchEvent(new CustomEvent("station:stream-safe", { detail: safe }));
  if (safe) clear(money);
  else if (!money.isConnected || !money.firstChild) clear(money, moneyStrip());
  const story = (i: LiveNewsItem) => {
    o.go(`/news?symbol=${encodeURIComponent(i.breaking!.symbol)}`);
    window.dispatchEvent(new CustomEvent("station:news-open", { detail: i.id }));
  };
  const chart = (i: LiveNewsItem) => (i.breaking!.why === "five" ? to.trade(i.breaking!.symbol) : story(i));
  const breaking = breakingLine({ chart, story, news: () => o.go("/news") });
  clear(app, head, leftOrders(), main, nav, money, phoneBar(), ...phoneNotices(), page?.path === "/replay" ? null : breaking);
  // The tab stays on its last symbol then, with Buy and Sell under it.
  if (tab === "trade" && asked && !opens) tell(`This is not ${asked}: the Trade tab cannot open it.`);
  document.title = `${page ? page.name : up.name} · JZ Terminal`;
  const side = openSide;
  openSide = undefined;
  if (page) o.pages[page.path](main);
  else if (tab === "trade") {
    endView = tradeView(main, to, side);
    tradeAgain = () => (endView = tradeView(main, to));
  } else if (tab === "askj") void askjPage(main);
  else endView = VIEWS[tab]!(main, to);
  welcome(app);
  if (path !== "/phone") void get("/api/clock").then((r) => r.status === 200 && window.dispatchEvent(new CustomEvent("station:clock", { detail: r.data })));
}
