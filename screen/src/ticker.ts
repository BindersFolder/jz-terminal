import "./newsticker.css";
import { get, errorOf } from "./api";
import { exhibitBody, filingBody, readerBody, releaseMark } from "./news";
import {
  ensureScannerSymbols,
  getMySymbols,
  getScannerSymbols,
  getTickerVisible,
  onLiveNews,
  onSymbolSets,
  onTickerVisible,
  sameStory,
  setMySymbols,
  setTickerVisible,
  type LiveNewsItem,
} from "./newsstream";
import { setOdd } from "./topmore";
import { stockAt } from "./stockmenu";
import { clear, fold, h, note } from "./ui";
import { lastText } from "./watchrow";
import { newsScore, openedHeadline, rankOf, sawHeadline } from "./newsrank";
import { onPicks } from "./picks";
import { bus, lastStockLink, linkParam, params, rememberLinkSymbol, TICKER_PATH, WINDOW_ID } from "./windows";

export type TickerFilter = "mine" | "scanner" | "all";

export const TICKER_FILTERS: [TickerFilter, string][] = [
  ["mine", "My symbols"],
  ["scanner", "Scanner rows"],
  ["all", "All"],
];

const FILTER_KEY = "news.ticker.filter";
const MUTE_KEY = "news.ticker.muted";
const TICKER_ITEMS_MAX = 40;
/** Slow enough to read a headline as it goes by. */
const PX_PER_SEC = 40;
const PRICES_MS = 15_000;
/** How often a logo the program is still getting is looked for again. */
const LOGO_TRIES = 40;

const isTickerFilter = (v: unknown): v is TickerFilter =>
  v === "mine" || v === "scanner" || v === "all";

function shareLinkedSymbol(sym: string) {
  try {
    localStorage.setItem("ws.symbol", sym);
  } catch {
  }
  const qLink = linkParam(params().get("link"), location.pathname === TICKER_PATH ? (lastStockLink() as "1") : "1");
  const targetLink = qLink === "none" ? "1" : qLink;
  rememberLinkSymbol(targetLink, sym);
  bus("jz.link").post({ from: WINDOW_ID, link: targetLink, symbol: sym });
  window.dispatchEvent(new CustomEvent("station:symbol", { detail: sym }));
}

/** Where a card leads. Without them a headline opens under the strip, and a ticker goes to the linked windows. */
export interface TickerDo {
  chart(symbol: string): void;
  story(item: LiveNewsItem): void;
}

const running = new Map<HTMLElement, () => void>();

/** Stops this strip, or every one. */
export function stopNewsTicker(el?: HTMLElement) {
  for (const [strip, stop] of [...running]) if (!el || el === strip) stop();
}

/** "9:58 AM", and the day for an older one. New York time. */
function cardTime(iso: string): string {
  const at = new Date(iso);
  if (Number.isNaN(at.getTime())) return "";
  const ny = (d: Date, o: Intl.DateTimeFormatOptions) => d.toLocaleString("en-US", { timeZone: "America/New_York", ...o });
  const day = (d: Date) => ny(d, { month: "short", day: "numeric" });
  return day(at) === day(new Date()) ? ny(at, { hour: "numeric", minute: "2-digit" }) : day(at);
}

const calm = () => typeof window.matchMedia === "function" && window.matchMedia("(prefers-reduced-motion: reduce)").matches;

/** Stocks whose logo was asked for on this page, and how often: null once it is known. */
const logoTries = new Map<string, number | null>();
/** A stock without a logo has its first letter there. */
function logoOf(symbol: string): { el: HTMLElement; again(): void } {
  const el = h("span", { class: "nt-logo", "aria-hidden": "true" }, symbol[0]);
  const look = () => {
    const tried = logoTries.get(symbol);
    const img = h("img", { alt: "", src: `/api/news/logo?symbol=${encodeURIComponent(symbol)}` }) as HTMLImageElement;
    img.addEventListener("load", () => {
      logoTries.set(symbol, null);
      clear(el, img);
      el.classList.add("has");
    });
    if (typeof tried !== "object") logoTries.set(symbol, (tried ?? 0) + 1);
  };
  look();
  return { el, again: () => !el.classList.contains("has") && (logoTries.get(symbol) ?? LOGO_TRIES) < LOGO_TRIES && look() };
}

let offSwitch = () => {};
/** Behind the "⋯" of News: hides the moving headlines and brings them back, and says there when they are hidden. */
export function tickerSwitch(): HTMLElement {
  const btn = h("button", { type: "button", class: "mini", onclick: () => void setTickerVisible(!getTickerVisible(), true) });
  const paint = (on: boolean) => {
    btn.textContent = on ? "Hide the news ticker" : "Show the news ticker";
    setOdd(btn, on ? null : "ticker hidden");
  };
  offSwitch();
  offSwitch = onTickerVisible(paint);
  paint(getTickerVisible());
  return btn;
}

/** Headlines on no stock that its own window has too, and how many of them at most. */
const MARKET = ["FED", "OIL", "MARKETS"];
const MARKET_MAX = 10;

/** `own`: in the ticker's own window, where it always shows and has the market's headlines as well. */
export function newsTickerStrip(act?: TickerDo, own = false): HTMLElement {
  const takes = (i: { card?: unknown; topics?: unknown }) => !!i.card || (own && Array.isArray(i.topics) && i.topics.some((t) => MARKET.includes(String(t).toUpperCase())));
  const savedFilter = localStorage.getItem(FILTER_KEY);
  let filter: TickerFilter = isTickerFilter(savedFilter) ? savedFilter : "all";
  let muted = localStorage.getItem(MUTE_KEY) === "1";
  let hovered = false;
  let visible = own || getTickerVisible();
  let items: LiveNewsItem[] = [];
  const freshIds = new Set<number>();
  const cards = new Map<number, Card>();
  let loadedInitial = false;
  let openSeq = 0;

  const track = h("div", { class: "nt-track" });
  const viewport = h("div", { class: "nt-viewport" }, track);
  const readerContent = h("div", { class: "nt-reader-body", "aria-live": "polite" });
  const closeReaderBtn = h(
    "button",
    { type: "button", class: "mini nt-close", "aria-label": "Close headline reader" },
    "Close",
  ) as HTMLButtonElement;
  const readerWrap = h(
    "article",
    { class: "nt-reader", "aria-label": "Ticker headline reader", hidden: true },
    h("div", { class: "nt-reader-bar" }, h("span", { class: "label" }, "HEADLINE"), closeReaderBtn),
    readerContent,
  );

  closeReaderBtn.addEventListener("click", () => {
    readerWrap.hidden = true;
    clear(readerContent);
  });

  const filterBtns = TICKER_FILTERS.map(([key, label]) => {
    const b = h(
      "button",
      {
        type: "button",
        class: "mini nt-filter",
        "data-ticker-filter": key,
        "aria-pressed": String(filter === key),
      },
      label,
    ) as HTMLButtonElement;
    b.addEventListener("click", () => {
      filter = key;
      try {
        localStorage.setItem(FILTER_KEY, key);
      } catch {
      }
      if (key === "scanner") void ensureScannerSymbols().then(renderTrack);
      syncControls();
      renderTrack();
    });
    return b;
  });

  const muteBtn = h(
    "button",
    {
      type: "button",
      class: "mini nt-mute",
      "data-ticker-mute": "1",
      "aria-pressed": String(muted),
      "aria-label": "Mute news ticker",
    },
    muted ? "Muted" : "Mute",
  ) as HTMLButtonElement;

  muteBtn.addEventListener("click", () => {
    muted = !muted;
    try {
      localStorage.setItem(MUTE_KEY, muted ? "1" : "0");
    } catch {
    }
    syncControls();
  });

  const hideBtn = h(
    "button",
    {
      type: "button",
      class: "mini nt-hide",
      "data-ticker-hide": "1",
      "aria-label": "Hide news ticker",
      title: "Hide the news ticker (it comes back from News's ⋯)",
    },
    "Hide",
  ) as HTMLButtonElement;

  hideBtn.addEventListener("click", () => {
    void setTickerVisible(false, true);
  });

  const more = fold([h("div", { class: "nt-filters", role: "group", "aria-label": "Ticker filter" }, ...filterBtns), h("div", { class: "nt-filters" }, muteBtn, hideBtn)], "News ticker", () => (muted ? "muted" : null));
  const el = h(
    "section",
    {
      class: "news-ticker",
      "aria-label": "News ticker",
      hidden: !visible,
      "data-paused": String(muted || hovered),
      "data-muted": String(muted),
    },
    h(
      "div",
      { class: "nt-bar" },
      viewport,
      more.el,
    ),
    readerWrap,
  );

  function syncControls() {
    for (const b of filterBtns) {
      const on = b.dataset.tickerFilter === filter;
      b.setAttribute("aria-pressed", String(on));
      b.classList.toggle("on", on);
    }
    muteBtn.setAttribute("aria-pressed", String(muted));
    muteBtn.textContent = muted ? "Muted" : "Mute";
    muteBtn.classList.toggle("on", muted);
    more.say();
    el.dataset.muted = String(muted);
    pause(muted || hovered);
    if (el.hidden === visible) {
      el.hidden = !visible;
      // The page has more room or less.
      window.dispatchEvent(new Event("resize"));
      if (visible) roll();
    }
  }

  function pause(on: boolean) {
    el.dataset.paused = String(on);
    if (on) step?.pause();
    else step?.play();
  }

  el.addEventListener("mouseenter", () => {
    hovered = true;
    syncControls();
  });
  el.addEventListener("mouseleave", () => {
    hovered = false;
    syncControls();
  });
  el.addEventListener("focusin", () => pause(true));
  // A press on a card leaves the focus where it was, in an order's box perhaps.
  if (act) track.addEventListener("mousedown", (e) => e.preventDefault());
  el.addEventListener("focusout", () => {
    if (!el.contains(document.activeElement)) syncControls();
  });

  async function openStory(item: LiveNewsItem) {
    openedHeadline(item);
    rank();
    if (act) return act.story(item);
    if (location.pathname === "/news" || location.pathname === "/w/news") {
      window.dispatchEvent(new CustomEvent("station:news-open", { detail: item.id }));
      return;
    }
    const seq = ++openSeq;
    readerWrap.hidden = false;
    clear(readerContent, note("Reading…", "info"));
    const r = await get(`/api/news/story?id=${encodeURIComponent(String(item.id))}`);
    if (seq !== openSeq) return;
    const err = errorOf(r);
    if (err) {
      clear(readerContent, note(`This headline cannot be opened: ${err}`, "bad"));
      return;
    }
    const openById = (nextId: number) =>
      void openStory({
        ...item,
        id: nextId,
      });
    clear(readerContent, ...readerBody(r.data, openById));
    if (r.data?.source === "SEC") {
      const more = h("div", { class: "nfiling" }, note("Reading the filing…", "info"));
      readerContent.append(more);
      const f = await get(`/api/news/filing?id=${encodeURIComponent(String(item.id))}`);
      if (seq !== openSeq) return;
      const fe = errorOf(f);
      if (fe) {
        clear(more, note(`The filing cannot be read here: ${fe}`, "warn"));
        return;
      }
      const readEx = async (exSeq: number, box: HTMLElement) => {
        clear(box, note("Reading…", "info"));
        const x = await get(
          `/api/news/exhibit?id=${encodeURIComponent(String(item.id))}&seq=${encodeURIComponent(String(exSeq))}`,
        );
        const xe = errorOf(x);
        if (xe) clear(box, note(`This exhibit cannot be read: ${xe}`, "bad"));
        else clear(box, ...exhibitBody(x.data));
      };
      clear(more, ...filingBody(f.data, readEx));
    }
  }

  function matchesFilter(i: LiveNewsItem): boolean {
    const mine = getMySymbols();
    const scan = getScannerSymbols();
    if (i.source === "NASDAQ-HALTS") {
      const allowed = filter === "scanner" ? scan : mine;
      return i.symbols.some((s) => allowed.includes(s));
    }
    if (filter === "mine") return i.symbols.some((s) => mine.includes(s));
    if (filter === "scanner") return i.symbols.some((s) => scan.includes(s));
    return true;
  }

  interface Card {
    el: HTMLElement;
    symbol: string;
    item: LiveNewsItem;
    last: number | null;
    quote(q: any): void;
    logo(): void;
  }

  function cardOf(i: LiveNewsItem): Card {
    const symbol = i.card ?? "";
    const isFresh = freshIds.has(i.id) && !muted;
    const logo = logoOf(symbol);
    const price = h("span", { class: "nt-price" });
    const change = h("span", { class: "nt-chg" });
    const who = stockAt(h("button", { type: "button", class: "nt-who", "aria-label": `Open ${symbol} in the chart` }, logo.el, h("b", { class: "nt-sym" }, symbol), price, change), symbol);
    who.addEventListener("click", () => {
      openedHeadline(i);
      if (act) act.chart(symbol);
      else shareLinkedSymbol(symbol);
    });
    const open = h("button", { type: "button", class: "nt-open", title: i.headline }, i.headline);
    open.addEventListener("click", () => void openStory(i));
    const node = h(
      "div",
      { class: `nt-item${i.release ? " nt-release" : ""}${isFresh ? " news-fresh" : ""}`, "data-id": String(i.id) },
      who,
      isFresh ? h("span", { class: "nt-new" }, "NEW") : null,
      i.release ? releaseMark("PR") : null,
      open,
      h("time", { class: "nt-time", datetime: i.published_at }, cardTime(i.published_at)),
    );
    if (!symbol) who.replaceWith(h("span", { class: "nt-who nt-market" }, h("b", { class: "nt-sym" }, "MARKET")));
    return {
      el: node,
      symbol,
      item: i,
      last: null,
      quote(q) {
        const last = typeof q?.last === "number" && Number.isFinite(q.last) ? q.last : null;
        const pct = last !== null && typeof q.change_ratio === "number" ? q.change_ratio * 100 : null;
        this.last = last;
        price.textContent = last === null ? "" : lastText(last);
        change.textContent = pct === null ? "" : `${pct > 0 ? "+" : pct < 0 ? "−" : ""}${Math.abs(pct).toFixed(2)}%`;
        change.className = `nt-chg${pct ? (pct > 0 ? " up" : " down") : ""}`;
      },
      logo: logo.again,
    };
  }

  /** The move of the first card out of the strip. After it that card goes to the end, and the next one moves. */
  let step: Animation | null = null;
  const widthOf = (c: Element) => c.getBoundingClientRect().width + parseFloat(getComputedStyle(track).columnGap || "0");
  function roll(from = 0) {
    const before = step;
    step = null;
    const first = track.firstElementChild;
    const room = viewport.getBoundingClientRect().width;
    const all = [...track.children].reduce((sum, c) => sum + widthOf(c), 0);
    // Few cards stand still: there is nothing to bring in.
    if (first && room > 0 && typeof track.animate === "function" && !calm() && all - widthOf(first) >= room) {
      const w = widthOf(first);
      const now = track.animate([{ transform: `translateX(${-from}px)` }, { transform: `translateX(${-w}px)` }], { duration: (Math.max(1, w - from) / PX_PER_SEC) * 1000, fill: "forwards" });
      step = now;
      now.onfinish = () => {
        if (!el.isConnected) return cleanup();
        // Its price may have made it wider or narrower on the way out.
        const left = w - widthOf(first);
        track.append(first);
        roll(left);
      };
      if (el.dataset.paused === "true") now.pause();
    }
    before?.cancel();
  }

  /** The likely ones stand out; none is hidden. */
  function rank() {
    for (const c of cards.values()) c.el.dataset.rank = rankOf(newsScore(c.item, c.last));
  }
  /** Cards come and go only where they are not seen: past the right end while the strip moves. */
  function renderTrack() {
    const shown = items.filter(matchesFilter);
    const want = new Set(shown.map((i) => i.id));
    const edge = step ? viewport.getBoundingClientRect().right : -Infinity;
    const past = (c: Element) => c.getBoundingClientRect().left >= edge;
    track.querySelector(".nt-empty")?.remove();
    for (const [id, c] of [...cards])
      if (!want.has(id)) {
        if (step && !past(c.el)) {
          // The oldest, dropped while it passes, goes once it is out of sight.
          if (!items.some((i) => i.id === id)) continue;
          step.cancel();
          step = null;
        }
        c.el.remove();
        cards.delete(id);
      }
    const at = step ? ([...track.children].find(past) ?? null) : track.firstElementChild;
    for (const i of shown) {
      if (cards.has(i.id)) continue;
      const c = cardOf(i);
      cards.set(i.id, c);
      track.insertBefore(c.el, at);
    }
    if (!shown.length) {
      const words = filter === "mine" ? "No headlines for your symbols yet." : filter === "scanner" ? "No headlines for scanner rows yet." : "Waiting for headlines…";
      track.append(h("span", { class: "dim nt-empty" }, words));
    }
    rank();
    if (!step) roll();
    void prices();
  }

  let asking = false;
  async function prices() {
    if (asking || document.hidden || !el.isConnected || el.hidden || el.checkVisibility?.() === false) return;
    const symbols = [...new Set([...cards.values()].map((c) => c.symbol).filter(Boolean))].slice(0, 50);
    if (!symbols.length) return;
    asking = true;
    const r = await get(`/api/alpaca/quotes?glance=true&symbols=${symbols.map(encodeURIComponent).join(",")}`);
    asking = false;
    const by = new Map<string, any>((r.status === 200 && Array.isArray(r.data?.quotes) ? r.data.quotes : []).map((q: any) => [q?.symbol, q]));
    for (const c of cards.values()) c.quote(by.get(c.symbol));
    rank();
  }
  const timer = setInterval(() => {
    if (!el.isConnected) return cleanup();
    void prices();
    for (const c of cards.values()) c.logo();
  }, PRICES_MS);

  async function loadInitial() {
    if (loadedInitial || !visible) return;
    loadedInitial = true;
    if (filter === "scanner") void ensureScannerSymbols();
    const r = await get("/api/news?filter=all&limit=200");
    if (r.status !== 200 || !r.data) {
      renderTrack();
      return;
    }
    if (Array.isArray(r.data.my_symbols)) setMySymbols(r.data.my_symbols);
    const fetched: any[] = Array.isArray(r.data.items) ? r.data.items : [];
    for (const raw of fetched) {
      const id = Number(raw?.id);
      if (!raw || !takes(raw) || !Number.isFinite(id) || !raw.headline || !raw.published_at) continue;
      const cand: LiveNewsItem = {
        id,
        published_at: String(raw.published_at),
        source: String(raw.source ?? ""),
        headline: String(raw.headline),
        link: typeof raw.link === "string" ? raw.link : null,
        symbols: Array.isArray(raw.symbols) ? raw.symbols.map((s: any) => String(s).toUpperCase()) : [],
        topics: Array.isArray(raw.topics) ? raw.topics.map((t: any) => String(t).toUpperCase()) : [],
        src: typeof raw.src === "string" ? raw.src : undefined,
        reads: typeof raw.reads === "string" ? raw.reads : undefined,
        card: raw.card ? String(raw.card) : null,
        release: raw.release === true,
      };
      if (!items.some((x) => x.id === cand.id || sameStory(x, cand))) {
        if (cand.card || items.filter((x) => !x.card).length < MARKET_MAX) items.push(cand);
      }
    }
    items = items.slice(0, TICKER_ITEMS_MAX);
    pruneFresh();
    renderTrack();
  }

  function pruneFresh() {
    const kept = new Set(items.map((x) => x.id));
    for (const id of freshIds) if (!kept.has(id)) freshIds.delete(id);
  }

  const offLive = onLiveNews((incoming) => {
    if (!el.isConnected) {
      cleanup();
      return;
    }
    let changed = false;
    for (const item of [...incoming].reverse()) {
      if (!takes(item) || item.story === false || items.some((x) => x.id === item.id || sameStory(x, item))) continue;
      freshIds.add(item.id);
      sawHeadline(item);
      items.unshift(item);
      changed = true;
    }
    if (items.length > TICKER_ITEMS_MAX) items.length = TICKER_ITEMS_MAX;
    pruneFresh();
    if (changed) renderTrack();
  });

  const offSyms = onSymbolSets(() => {
    if (!el.isConnected) return cleanup();
    renderTrack();
  });

  // On a page others follow the Day list already; the ticker's own window has to itself.
  const offPicks = own ? onPicks(rank) : () => {};
  const offVis = onTickerVisible((on) => {
    if (!el.isConnected) return cleanup();
    visible = own || on;
    syncControls();
    if (visible && !loadedInitial) void loadInitial();
  });

  function cleanup() {
    offLive();
    offSyms();
    offVis();
    offPicks();
    clearInterval(timer);
    step?.cancel();
    step = null;
    running.delete(el);
  }
  running.set(el, cleanup);

  syncControls();
  renderTrack();
  if (visible) void loadInitial();
  return el;
}
