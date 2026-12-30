import { liveBadge } from "./live";
import "@fontsource/ibm-plex-mono/400.css";
import "@fontsource/ibm-plex-mono/600.css";
import "./style.css";
import { get, getWithin, post, READ_MS, type Reply } from "./api";
import { pageFor, fkeyPath, listAddon, listedPages, oldBotsPath, oldFeedPath, PAGES_CHANGED } from "./nav";
import { icon, pageRail, pageTabs, rememberPage, showLit } from "./rail";
import { setPageTape, watchTape } from "./watchTape";
import { pagesList } from "./pagesmenu";
import { moreSection, setOdd, topMore } from "./topmore";
import { marketClock } from "./marketclock";
import { applyTextSize, followTextSize } from "./textsize";
import { applyTone, followTone, tonePicker } from "./theme";
import { hotkeysButton, installHotkeys } from "./hotkeys";
import { kalshiBadge, kalshiPage } from "./kalshi";
import { h, clear, wireSources } from "./ui";
import { mountDevPin } from "./devpin";
import { ibkrConn } from "./ibkrconn";
import { parseCommand, ticketPath, windowPath } from "./command";
import { layoutWords } from "./layouts";
import { cancelFromCommand } from "./cmdcancel";
import { PNL_PATH, TICKER_PATH, dayDesk, fitWindow, bus, DESK, DESK_LINK, deskKey, JOIN_DESK, lastLinkSymbol, openWindow, panelOf, PANELS, params, setParams, setTitle, symbolParam, windowHead, windowHref, windowMode, WINDOW_ID, withParams, type DeskKey, type WindowPlace } from "./windows";
import { closeDesk, deskHere, deskLines, deskOpen, jzMark, railOut, toDesk } from "./desk";
import { singlePanel } from "./pages/single";
import { workspace } from "./pages/workspace";
import { desk } from "./pages/desk";
import { market } from "./pages/market";
import { replayPage } from "./pages/replay";
import { optionsPage } from "./pages/options";
import { oneTicket, oldTicketPath } from "./pages/oneticket";
import { strategies } from "./pages/strategies";
import { limits } from "./pages/limits";
import { logs } from "./pages/logs";
import { fills } from "./pages/fills";
import { setup, firstRun, login } from "./pages/setup";
import { newsPage } from "./news";
import { ensureNewsStream, onFocusLive, stopNewsStream, type LiveNewsItem } from "./newsstream";
import { breakingLine } from "./breaking";
import { noticesMenu, noticeSpot, say } from "./notices";
import { newsTickerStrip, stopNewsTicker } from "./ticker";
import { drawerButtons, keepDrawer, newsDrawer, restDrawer } from "./drawers";
import { watchesPage, ideasPage } from "./pages/watches";
import { researchPage } from "./pages/research";
import { scannerPage } from "./pages/scanner";
import { leftOrders } from "./leftorder";
import { daytradeOn, sendToTile } from "./daytrade/page";
import { dayDeskPage } from "./pages/daydesk";
import { accountsPage } from "./pages/accounts";
import { findPage } from "./pages/findwindow";
import { moneyPage } from "./pages/moneywindow";
import { askjPage } from "./pages/askj";
import { inplayPage } from "./pages/inplay";
import { botsPage } from "./pages/bots";
import { LEAVE, SIGNED_IN, SIGNED_OUT } from "./orderreq";
import { endRecording, recordButton, recordingNow, recordStock, sayFor, tellRecording } from "./record";
import { OPEN, recordBy, rightClicks } from "./stockmenu";
import { isReplayInitialSafe, mountSafeSlots, replayCancelRefusal } from "./replay/shell";
import { load } from "./phone/install";
import { openedAt, phoneMode, phoneNear, phonePath } from "./phone/mode";
import { phoneShell } from "./phone/shell";

const app = document.getElementById("app")!;
const strip = document.getElementById("src")!;
wireSources(strip);

const holdingsAccounts = (el: HTMLElement) => accountsPage(el, { initialView: "holdings" });

const RENDER: Record<string, (el: HTMLElement) => unknown> = {
  "/": workspace,
  "/askj": askjPage,
  "/inplay": inplayPage,
  "/bots": botsPage,
  "/books": desk,
  "/accounts": accountsPage,
  "/market": market,
  "/replay": replayPage,
  "/options": optionsPage,
  "/ticket": oneTicket,
  "/strategies": strategies,
  "/limits": limits,
  "/logs": logs,
  "/fills": fills,
  "/setup": setup,
  "/news": newsPage,
  "/watches": watchesPage,
  "/ideas": ideasPage,
  "/kalshi": kalshiPage,
  "/research": researchPage,
  "/scanner": scannerPage,
  "/daytrade": dayDeskPage,
  "/holdings": holdingsAccounts,
};

/** The desk's pages. */
const DESK_PAGE: Record<Exclude<DeskKey, "read">, (el: HTMLElement, place: WindowPlace) => unknown> = {
  find: findPage,
  money: moneyPage,
};

let session: any = null;
let atLogin = false;
let remoteFocusWired = false;
/** The last look at the session failed: the page is one line and a button. */
let unread = false;
let detachSafe: (() => void) | undefined;

const sessionBus = bus("jz.session");
const loggedIn = () => {
  sessionBus.post({ from: WINDOW_ID, kind: "in" });
  boot();
};

let booting: Promise<unknown> | null = null;
function boot(): Promise<unknown> {
  booting ??= look().finally(() => (booting = null));
  return booting;
}

async function look() {
  const r = await getWithin("/api/session", READ_MS);
  detachSafe?.();
  detachSafe = undefined;
  window.dispatchEvent(new Event(LEAVE));
  session = r.data ?? {};
  atLogin = false;
  window.dispatchEvent(new Event(r.status === 200 && session.logged_in && !session.setup_needed ? SIGNED_IN : SIGNED_OUT));
  if (r.status !== 200 || !session.logged_in) {
    stopNewsTicker();
    restDrawer();
    setPageTape(null);
  }
  app.className = "";
  unread = r.status !== 200;
  if (unread) return noAnswer(session.error ?? "The program did not answer.");
  if (session.setup_needed) return firstRun(app, session, loggedIn);
  if (!session.logged_in) {
    atLogin = true;
    return login(app, session, loggedIn);
  }
  mountDevPin();
  if (!phoneMode() && !remoteFocusWired) {
    remoteFocusWired = true;
    onFocusLive((ev) => {
      if (ev.target === "tile") sendToTile(ev.symbol, ev.tile ?? 0);
      else showSymbol(ev.symbol);
    });
  }
  shell();
}

// A Home Screen app has no reload button, and its page lies under the phone's clock.
function noAnswer(words: string) {
  const again = h("button", { type: "button" }, "Try again") as HTMLButtonElement;
  again.addEventListener("click", () => {
    again.disabled = true;
    again.textContent = "Trying…";
    void boot();
  });
  clear(app, h("div", { style: "padding-top: env(safe-area-inset-top)" }, h("p", { class: "note bad" }, words), again));
}

/** Back in view or online: a look that failed is made again, and so is one still out if it fails. */
function lookAgain() {
  if (document.hidden) return;
  if (booting) void booting.then(() => unread && void boot());
  else if (unread) void boot();
}
window.addEventListener("online", lookAgain);

sessionBus.on((m) => {
  if (!m || m.from === WINDOW_ID) return;
  if (m.kind === "in" && (atLogin || unread)) boot();
  if (m.kind === "out" && !atLogin) boot();
});

document.addEventListener("visibilitychange", async () => {
  lookAgain();
  if (document.hidden || !atLogin) return;
  const r = await get("/api/session");
  if (r.status === 200 && r.data?.logged_in && atLogin) boot();
});

function go(path: string) {
  history.pushState(null, "", path);
  shell();
}

/** From the Bots page to one of its bots, and back: in the window it has. */
const oneBot = (path: string) => location.pathname === "/bots" && new URL(path, location.origin).pathname === "/bots";

function open(path: string) {
  if (phoneMode()) go(phonePath(path));
  else if (windowMode()) toDesk(path) || (oneBot(path) ? go(windowHref(path)) : openWindow(path));
  else go(path);
}

const said = h("span", { class: "cmd-said", role: "status", "aria-live": "polite" });
const cancels = h("div", { class: "cmd-cxhost" });

const onDesk = () => location.pathname === "/" || dayDesk();

/** A symbol picked anywhere outside the panels: into the main screen's chart. */
function showSymbol(symbol: string) {
  if (onDesk()) window.dispatchEvent(new CustomEvent("station:symbol", { detail: symbol }));
  else go(`/?symbol=${encodeURIComponent(symbol)}`);
}

function run(text: string) {
  const c = parseCommand(text);
  clear(said);
  switch (c.kind) {
    case "empty":
      return;
    case "symbol":
      showSymbol(c.symbol);
      return clear(said, `${c.symbol} in the chart`);
    case "window":
      openWindow(windowPath(c));
      return clear(said, `New window: ${windowPath(c)}`);
    case "layout": {
      const tell = (t: string) => clear(said, t);
      if (onDesk()) window.dispatchEvent(new CustomEvent("station:layout", { detail: { name: c.name, say: tell } }));
      else if (c.name) go(`/?layout=${encodeURIComponent(c.name)}`);
      else tell(layoutWords());
      return;
    }
    case "page":
      return go(c.path);
    case "ticket":
      go(ticketPath(c));
      return clear(said, "Ticket filled in: check it, Preview, then Send. Nothing is sent from here.");
    case "news":
      if (!taken("station:news", c.symbol)) {
        if (!onDesk()) return go(c.symbol ? `/news?symbol=${encodeURIComponent(c.symbol)}` : "/news");
        newsDrawer(c.symbol);
      }
      return clear(said, c.symbol ? `News for ${c.symbol}` : "News");
    case "scan":
    case "claude": {
      const [what, detail] = c.kind === "scan" ? [`Scanning ${c.target ?? "the first watchlist"}`, c.target] : ["Asked Claude", c.text];
      if (!taken(`station:${c.kind}`, detail)) {
        sessionStorage.setItem("ws.pending", JSON.stringify(c));
        go("/askj?tab=chat");
      }
      return clear(said, `${what}: the answer shows in AskJ`);
    }
    case "watch":
      post("/api/watches", { kind: "price", symbol: c.symbol, cond: c.cond, level: c.level }).then((r) => {
        clear(said, r.status === 200 ? `Watch ${r.data.id}: ${r.data.label} (it tells you; it never sends)` : (r.data?.error ?? "The watch was not made."));
      });
      return clear(said, "Making the watch…");
    case "cancel": {
      const blocked = replayCancelRefusal(pageFor(location.pathname).path);
      if (blocked) return clear(said, blocked);
      return void cancelFromCommand(cancels, c.target);
    }
    case "problem":
      return clear(said, c.words);
  }
}

/** Whether the open page has a panel for it. */
const taken = (event: string, detail: unknown) => !window.dispatchEvent(new CustomEvent(event, { detail, cancelable: true }));

/** One headline's story where News is open, or else in the News drawer. */
function openStory(item: LiveNewsItem) {
  const open = () => taken("station:news-open", item.id);
  if (open()) return;
  newsDrawer(item.breaking?.symbol ?? null);
  open();
}

let telegramOff = false;
function telegram(usable: unknown) {
  telegramOff = usable === false;
  // The day in its kind: said once each day it lasts.
  if (telegramOff) say(`telegram.off.${new Date().toLocaleDateString("en-CA")}`, "Telegram does not answer or is not set up: alerts show only on this screen.", { still: () => telegramOff });
}
window.addEventListener("station:telegram", (e) => telegram((e as CustomEvent).detail));

/** A connection's badge, with a word on the "⋯" while it fails. */
function watched(name: string, badge: HTMLElement): HTMLElement {
  const look = () => setOdd(badge, badge.querySelector(".down") ? `${name} down` : null, true);
  new MutationObserver(look).observe(badge, { subtree: true, childList: true, attributes: true, attributeFilter: ["class"] });
  return badge;
}

/** The one bar over every page. What is used less, or was read once, is behind its "⋯". */
function topBar(tabs: HTMLElement, moneySlot: HTMLElement, chipsSlot: HTMLElement): HTMLElement {
  const isReplay = pageFor(location.pathname).path === "/replay";
  const status = get("/api/setup/status");
  const wb = h("span", { "aria-live": "polite" });
  void status.then((r) => {
    if (r.status !== 200) return;
    telegram(r.data?.telegram_usable);
    if (r.data?.webull_last_day) clear(wb, h("a", { class: "no-telegram wb-ends", href: "/setup?tab=brokers", "data-nav": "1" }, String(r.data.webull_last_day)));
  });
  const input = h("input", {
    id: "cmd",
    type: "text",
    autocomplete: "off",
    autocapitalize: "characters",
    spellcheck: "false",
    placeholder: "Symbol or command",
    "aria-label": "Symbol or command",
    title: "GLDM · buy 10 GLDM · news · scan · a page's name · a question for AskJ",
  }) as HTMLInputElement;
  const form = h(
    "form",
    {
      class: "cmd",
      role: "search",
      onsubmit: (e: Event) => {
        e.preventDefault();
        run(input.value);
        input.select();
      },
    },
    input,
  );
  const empty = noticeSpot();
  const breaking = breakingLine({ chart: (i) => showSymbol(i.breaking!.symbol), story: openStory, news: () => newsDrawer(null) });
  // No live headline over a day played again: there it goes in the log only.
  if (!isReplay) empty.append(breaking);
  const mode = h("span", { class: "conn" }, "Program ", h("span", { class: `mode ${session.mode}` }, String(session.mode ?? "").toUpperCase()));
  const paper = session.mode === "paper";
  const more = topMore(
    moreSection("Pages", pagesList()),
    h("section", { class: "more-sec layout-slot" }),
    moreSection("Account", moneySlot, chipsSlot),
    moreSection("Connections", paper ? mode : null, watched("IBKR", ibkrConn(status)), watched("Kalshi", kalshiBadge(status.then((r) => r.data)))),
    moreSection("Screen", tonePicker(), hotkeysButton(), h("button", { type: "button", class: "log-out", onclick: tap(logout) }, "Log out")),
  );
  return h(
    "header",
    { class: "top" },
    form,
    noticesMenu(),
    tabs,
    h("div", { class: "top-mid" }, h("div", { class: "head-slot" }), said, empty),
    paper ? null : mode,
    liveBadge(),
    wb,
    phoneNear() ? h("button", { type: "button", class: "mini to-phone", onclick: tap(() => load("/phone")) }, "Phone layout") : null,
    marketClock(noticeSpot()),
    more.el,
    isReplay ? null : cancels,
  );
}

let leaving: Promise<string | null> | null = null;
/** Logs out, or gives why not in words: the page and the session then stay as they were. */
function logout(): Promise<string | null> {
  leaving ??= signOut().finally(() => (leaving = null));
  return leaving;
}

async function signOut(): Promise<string | null> {
  const saving = endRecording();
  if (saving) await saving;
  stopNewsStream();
  // Before the request: what is previewed can be ended at its ticket only while the session stands.
  window.dispatchEvent(new Event(SIGNED_OUT));
  let t: ReturnType<typeof setTimeout> | undefined;
  const late = new Promise<Reply>((done) => (t = setTimeout(() => done({ status: 0, data: null }), READ_MS)));
  const r = await Promise.race([post("/api/logout", {}), late]).finally(() => clearTimeout(t));
  if (r.status !== 200) {
    // Found signed out by another read meanwhile: the sign-in page is up.
    if (!session?.logged_in) return null;
    ensureNewsStream();
    window.dispatchEvent(new Event(SIGNED_IN));
    return `Not logged out: ${r.status ? (r.data?.error ?? `HTTP ${r.status}`) : "the program did not answer"}. You are still signed in. Try again.`;
  }
  sessionBus.post({ from: WINDOW_ID, kind: "out" });
  boot();
  return null;
}

/** What could not be done is said in the strip at the foot, in the one that shows by then. */
const tap = (does: () => Promise<string | null>) => () => {
  const tell = (words: string | null) => {
    const line = app.querySelector<HTMLElement>('nav.fkeys > [role="alert"]');
    if (!line) return;
    clear(line, words);
    line.hidden = !words;
  };
  tell(null);
  void does().then(tell);
};

/** The strip at the foot: there only for the tape and for what could not be done. */
const keyStrip = (tape: HTMLElement) => h("nav", { class: "fkeys", "aria-label": "Tape" }, tape, h("span", { class: "spacer" }), h("span", { class: "bad", role: "alert", hidden: true }));

/** WINDOWS as the rail's last button. */
function railWindows(): HTMLElement {
  const menu = windowsMenu();
  const btn = menu.querySelector<HTMLElement>(".win-btn")!;
  btn.className = "rail-a win-btn";
  clear(btn, icon("windows"), "Windows");
  return menu;
}

/** Makes this window the desk's Trade. A Trade that is already open keeps what was typed in it. */
function trade(symbol: string) {
  if (location.pathname !== "/") return go(withParams("/", "", { layout: "MAIN", link: DESK_LINK, symbol }));
  window.dispatchEvent(new Event(JOIN_DESK));
  const open = params().get("layout");
  const say = (words: string) => words !== "Layout MAIN" && clear(said, words);
  if (open && open.toUpperCase() !== "MAIN") window.dispatchEvent(new CustomEvent("station:layout", { detail: { name: "MAIN", say } }));
}

/** One more stock's window, on no color: each keeps its own boxes. */
function newScreen(): string {
  const n = (Number(localStorage.getItem("ws.screens")) || 0) % 99 + 1;
  localStorage.setItem("ws.screens", String(n));
  const s = symbolParam(localStorage.getItem("ws.symbol")) ?? "SPY";
  return `/?layout=STOCK&w=1&symbol=${encodeURIComponent(s)}&set=${n}`;
}

// Windows, in the rail: the desk, and any panel or page in a window of its own.
function windowsMenu(): HTMLElement {
  const sym = () => symbolParam(onDesk() ? params().get("symbol") : null) ?? symbolParam(localStorage.getItem("ws.symbol")) ?? "SPY";
  const of = (path: string) => () => `${path}?symbol=${encodeURIComponent(sym())}`;
  const items: [string, () => string][] = [
    ["New chart window", of(PANELS.chart.path)],
    ["Trade screen", newScreen],
    ["Orders and P&L", () => PNL_PATH],
    ["News ticker", () => TICKER_PATH],
    ["Watchlist", () => PANELS.watchlists.path],
    ["Books", () => PANELS.books.path],
    ["Orders and positions", () => PANELS.orders.path],
    ["Level 2 & Tape", of(PANELS.level2.path)],
    ["Quick Trade", of(PANELS.trade.path)],
    ["News", () => PANELS.news.path],
    ...["ORDER"].map((n): [string, () => string] => [n === "ORDER" ? "Order window" : n.replace("STOCK", "Stock"), () => `/?layout=${encodeURIComponent(n)}&w=1`]),
    ["AskJ", () => PANELS.askj.path],
    ["Market", () => "/market"],
    ["Options", of("/options")],
    ["Ticket", () => "/ticket"],
    ["Kalshi", () => "/kalshi"],
    ["Day trade", () => "/daytrade"],
    ["Day trade tiles", () => "/daytrade?tiles=1"],
    ["Accounts & Holdings", () => "/accounts"],
  ];
  const btn = h("button", { type: "button", class: "fkey win-btn", "aria-haspopup": "true", "aria-expanded": "false" }, "Windows") as HTMLButtonElement;
  const list = h("div", { class: "cmenu-list win-list", role: "menu", hidden: true });
  const close = () => {
    list.hidden = true;
    btn.setAttribute("aria-expanded", "false");
  };
  const desk = deskLines(sym, trade, close);
  list.append(
    ...desk.els,
    ...items.map(([name, href]) =>
      h("button", { type: "button", role: "menuitem", onclick: () => (close(), openWindow(href())) }, name),
    ),
  );
  const day = [...list.children].find((b) => b.textContent === "Day trade") as HTMLElement;
  btn.addEventListener("click", () => {
    const opening = list.hidden;
    if (opening) desk.opening();
    day.hidden = !listedPages().some((p) => p.path === "/daytrade");
    list.hidden = !opening;
    btn.setAttribute("aria-expanded", String(opening));
  });
  const wrap = h("div", { class: "cmenu win-menu" }, btn, list);
  wrap.addEventListener("keydown", (e) => {
    if (e.key === "Escape") close();
  });
  const outside = (e: Event) => {
    if (!wrap.isConnected) return document.removeEventListener("click", outside);
    if (!wrap.contains(e.target as Node)) close();
  };
  document.addEventListener("click", outside);
  return wrap;
}

function windowShell() {
  stopNewsTicker();
  oldAddress();
  if (location.pathname === TICKER_PATH) {
    app.className = "win-app nt-own";
    clear(app, h("main", { id: "page", class: "win" }, newsTickerStrip(undefined, true)));
    document.title = "News ticker · JZ Terminal";
    return;
  }
  const key = panelOf(location.pathname);
  const part = deskKey();
  const page = pageFor(location.pathname);
  const ws = !key && (!part || part === "read") && (page.path === "/" || dayDesk());
  // Of the desk's windows Trade alone says who holds the login and shows an account.
  const badge = !part && (!key || key === "books" || key === "orders") ? liveBadge() : null;
  const head = windowHead(part ? DESK[part].name : key ? PANELS[key].name : page.name, !key && !part && page.real === true, noticesMenu(), noticeSpot());
  if (badge) head.extra.append(badge);
  if (page.path !== "/replay") head.extra.append(said, recordButton("bar"));
  // Opened again after a while, it starts with the symbol the others show now.
  const now = part === "read" && params().get("link") === DESK_LINK ? (lastLinkSymbol(DESK_LINK) ?? params().get("symbol")) : null;
  if (now) setParams({ symbol: now });
  const initialSafe = !key && !part && isReplayInitialSafe(page.path, location.search);
  const main = h("main", { id: "page", class: key ? "win" : ws ? "ws" : "pg win-pg" });
  app.className = key ? "win-app" : ws ? `win-app ws-app${fitWindow() ? " fit-win" : ""}` : "win-app win-whole";
  const chipsSlot = h("span", { class: "chips-slot", hidden: true });
  const moneySlot = h("div", { class: "money-slot" });
  head.el.append(chipsSlot);
  detachSafe?.();
  detachSafe = undefined;
  window.dispatchEvent(new CustomEvent("station:stream-safe", { detail: initialSafe }));
  const row = head.el;
  clear(app, row, moneySlot, leftOrders(), main);
  // The order window's form names its own account: the strip, which may show another one, is behind the "⋯".
  if (key === "trade" || fitWindow()) head.more(moneySlot);
  if (key === "news") row.after(newsTickerStrip());
  if (!part) detachSafe = mountSafeSlots(chipsSlot, moneySlot, initialSafe);
  deskHere(paintDesk);
  if (key === "orders" && params().get("with") === "pnl") {
    main.className = "pg win-pg";
    setTitle("Orders and P&L");
    return void moneyPage(main, head);
  }
  if (key) return void singlePanel(main, key, head.extra);
  if (part === "find" || part === "money") DESK_PAGE[part](main, head);
  else RENDER[page.path](main);
  if (part) head.more(h("button", { type: "button", class: "desk-close", onclick: () => void closeDesk() }, "Close the desk"));
}

/** While the desk is open, its Trade window has the chart's room for the rail's. */
function paintDesk() {
  const on = !windowMode() && deskOpen();
  app.classList.toggle("desk-money", on && deskOpen("money"));
  if (app.classList.contains("desk-open") === on) return;
  app.classList.toggle("desk-open", on);
  railOut(false);
  // The page is wider or narrower now.
  window.dispatchEvent(new Event("resize"));
}

/** An address from before a page moved opens it where it is now. */
function oldAddress() {
  const to = oldTicketPath(location.pathname, location.search) ?? oldBotsPath(location.pathname, location.search) ?? oldFeedPath(location.pathname, location.search);
  if (to) history.replaceState(history.state, "", to);
}

let rail: HTMLElement | null = null;
let tabs: HTMLElement | null = null;

// A page listed or taken off redraws the rail, the tabs and the list of pages, never the page.
window.addEventListener(PAGES_CHANGED, () => {
  if (!rail?.isConnected || !tabs?.isConnected) return;
  const path = pageFor(location.pathname).path;
  const [oldRail, oldTabs] = [rail, tabs];
  oldRail.replaceWith((rail = pageRail(path, ...(oldRail.querySelector(".rail-foot")!.children as Iterable<HTMLElement>))));
  oldTabs.replaceWith((tabs = pageTabs(path)));
  app.querySelector(".pages-list")?.replaceWith(pagesList());
  showLit(rail);
  showLit(tabs);
});

function shell() {
  detachSafe?.();
  detachSafe = undefined;
  window.dispatchEvent(new Event(LEAVE));
  clear(cancels);
  const windowed = windowMode();
  if (phoneMode() || windowed) restDrawer();
  void daytradeOn().then((on) => listAddon("/daytrade", on));
  if (phoneMode()) {
    oldAddress();
    setPageTape(null);
    return phoneShell(app, { go, logout, pages: RENDER });
  }
  if (windowed) {
    setPageTape(null);
    return windowShell();
  }
  oldAddress();
  const page = pageFor(location.pathname);
  const initialSafe = isReplayInitialSafe(page.path, location.search);
  // Back from another page, Trade follows the desk's symbol again.
  if (location.pathname === "/" && deskOpen() && !params().get("link")) setParams({ link: DESK_LINK, symbol: params().get("symbol") ?? lastLinkSymbol(DESK_LINK) });
  const isWs = page.path === "/" || dayDesk();
  const main = h("main", { id: "page", class: isWs ? "ws" : "pg" });
  app.className = isWs ? "ws-app has-rail" : "has-rail";
  const tape = watchTape();
  setPageTape(tape);
  rememberPage(page.path);
  // Replay plays a day from the program's own history: no live book, list or headline over it.
  const live = page.path !== "/replay";
  if (!live) restDrawer();
  rail = pageRail(page.path, recordButton("rail", !live), ...(live ? drawerButtons(showSymbol) : []), railWindows());
  tabs = pageTabs(page.path);
  const moneySlot = h("div", { class: "money-slot" });
  const chipsSlot = h("span", { class: "chips-slot", hidden: true });
  window.dispatchEvent(new CustomEvent("station:stream-safe", { detail: initialSafe }));
  // The moving headlines are Trade's: over the chart, in a line of their own.
  const ticker = isWs ? newsTickerStrip({ chart: showSymbol, story: openStory }) : null;
  clear(app, rail, topBar(tabs, moneySlot, chipsSlot), leftOrders(), ticker, main, keyStrip(tape.el));
  detachSafe = mountSafeSlots(chipsSlot, moneySlot, initialSafe);
  app.querySelector("header.top")?.prepend(jzMark(), h("span", { class: "win-name jz-name", hidden: page.path !== "/" }, page.name));
  deskHere(paintDesk);
  showLit(rail);
  showLit(tabs);
  document.title = `${page.name} · JZ Terminal`;
  RENDER[page.path](main);
  if (live) keepDrawer();
}

document.addEventListener("click", (e) => {
  const a = (e.target as HTMLElement | null)?.closest?.("a[data-nav]") as HTMLAnchorElement | null;
  if (!a || e.metaKey || e.ctrlKey) return;
  e.preventDefault();
  open(a.getAttribute("href") ?? "/");
});
document.addEventListener("keydown", (e) => {
  if (!session?.logged_in || atLogin || windowMode() || e.altKey || e.ctrlKey || e.metaKey) return;
  const path = fkeyPath(e.key);
  if (!path) return;
  e.preventDefault();
  go(path);
});
window.addEventListener("popstate", () => (session?.logged_in && !atLogin ? shell() : boot()));
window.addEventListener("station:logged-out", () => {
  if (!atLogin) boot();
});

tellRecording(sayFor(said));
recordBy({ now: recordingNow, tap: recordStock });
rightClicks();
window.addEventListener(OPEN, (e) => {
  const symbol = String((e as CustomEvent).detail);
  if (windowMode()) open(`/?symbol=${encodeURIComponent(symbol)}`);
  else showSymbol(symbol);
});
applyTextSize();
followTextSize();
applyTone();
followTone();
installHotkeys();
openedAt();
boot();
