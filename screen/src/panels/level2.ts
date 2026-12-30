import { get, errorOf } from "../api";
import { askjLines } from "./askjlines";
import { LADDER_ROWS, ladderTable, newLadder } from "./ladder";
import { TRADE_PRICE_EVENT, getActiveBroker } from "../activeBroker";
import { h, num, clear, fold, wpanel } from "../ui";
import { dataTime, FRESH_S, oldMark, STANDS_S } from "../chartdata";
import { clock } from "../fmt";
import { say } from "../notices";
import { detectInstrumentKind, getServerPhase } from "../tradinghours";

export type Level2Tab = "both" | "l2" | "ladder" | "tape";
export type L2Source = "auto" | "schwab" | "gateway" | "moomoo";
export type L2Depth = "15" | "30" | "50" | "100" | "all";

const BOOK_MS = 2500;
const RECONNECT_MS = 10_000;
/** Polls to sit out after the gateway's stream fails (a builder default). */
const GATEWAY_REST = 4;
/** The longest a press holds the book still (a builder default). */
const PRESS_MS = 800;
const SOURCE_KEY = "ts.l2.source";
const DEPTH_KEY = "ts.l2.depth";
const DEFAULT_DEPTH: L2Depth = "30";
const DEPTH_OPTIONS: readonly { value: L2Depth; label: string }[] = [
  { value: "15", label: "15 rows" },
  { value: "30", label: "30 rows" },
  { value: "50", label: "50 rows" },
  { value: "100", label: "100 rows" },
  { value: "all", label: "ALL" },
];

interface NormQuote {
  symbol: string;
  last: number | null;
  close: number | null;
  open: number | null;
  high: number | null;
  low: number | null;
  volume: number | null;
  bid: number | null;
  ask: number | null;
  bidSize: number | null;
  askSize: number | null;
  changePct: number | null;
  source: string;
  src: string;
  /** When it came, how old it was then by its own time (null: it says none), and whether it is from a live stream. */
  heard: number;
  age: number | null;
  live: boolean;
}

/** Prints kept, enough to fill a tall window. */
const TICKS_KEPT = 160;
const BIG_PRINT = 5000;

const finite = (v: unknown): v is number => typeof v === "number" && Number.isFinite(v);
const px = (v: number | null | undefined) => (finite(v) ? v.toFixed(v < 1 ? 4 : 2) : "—");
const sz = (v: number | null | undefined) => (finite(v) ? Math.round(v).toLocaleString("en-US") : "");
const volWords = (v: number | null | undefined) => {
  if (!finite(v)) return "—";
  if (v >= 1e9) return `${(v / 1e9).toFixed(2)}B`;
  if (v >= 1e6) return `${(v / 1e6).toFixed(2)}M`;
  if (v >= 1e3) return `${(v / 1e3).toFixed(1)}K`;
  return String(Math.round(v));
};

function isL2Source(v: string | null): v is L2Source {
  return v === "auto" || v === "schwab" || v === "gateway" || v === "moomoo";
}

/** The venue in four letters, so both sides fit a narrow panel. */
function venueShort(v: string | undefined): string {
  return v === "NASDAQ" ? "NSDQ" : v ?? "";
}

function loadSource(): L2Source {
  try {
    const v = localStorage.getItem(SOURCE_KEY);
    if (isL2Source(v)) return v;
  } catch {
  }
  return "auto";
}

function saveSource(src: L2Source) {
  try {
    localStorage.setItem(SOURCE_KEY, src);
  } catch {
  }
}

function isL2Depth(v: string | null): v is L2Depth {
  return v === "15" || v === "30" || v === "50" || v === "100" || v === "all";
}

function loadDepth(unset: L2Depth): L2Depth {
  try {
    const v = localStorage.getItem(DEPTH_KEY);
    if (isL2Depth(v)) return v;
  } catch {
  }
  return unset;
}

function saveDepth(depth: L2Depth) {
  try {
    localStorage.setItem(DEPTH_KEY, depth);
  } catch {
  }
}

function depthLimit(depth: L2Depth): number {
  return depth === "all" ? Infinity : Number(depth);
}

function emitPricePick(symbol: string, price: number, side: "bid" | "ask", onPricePick?: (p: number) => void) {
  onPricePick?.(price);
  if (typeof window !== "undefined") {
    window.dispatchEvent(new CustomEvent(TRADE_PRICE_EVENT, { detail: { symbol, price, side } }));
  }
}

export interface BookLevel {
  price: number;
  size: number;
  venue?: string;
}

/** The book, best prices first, each size with its bar. With `pick` a price is a button, and each row names its venue. */
export function bookTable(bids: BookLevel[], asks: BookLevel[], pick?: (price: number, side: "bid" | "ask") => void): HTMLElement {
  const most = Math.max(1, ...bids.map((l) => l.size), ...asks.map((l) => l.size));
  const venue = (l?: BookLevel) => (pick ? h("td", { class: "mm-v", title: l?.venue || null }, venueShort(l?.venue)) : null);
  const priced = (l: BookLevel | undefined, side: "bid" | "ask") => {
    const cls = side === "bid" ? "up" : "down";
    return h(
      "td",
      { class: `mm-${side} ${cls}` },
      l ? h("span", { class: "mm-bar", style: `width:${Math.round((l.size / most) * 100)}%`, "aria-hidden": "true" }) : null,
      !l ? "" : pick ? h("button", { type: "button", class: `l2-px-btn ${cls}`, title: `Set limit to ${px(l.price)}`, onclick: () => pick(l.price, side) }, px(l.price)) : px(l.price),
    );
  };
  const size = (l?: BookLevel) => h("td", { class: "r" }, l ? sz(l.size) : "");
  const mpid = () => (pick ? h("th", {}, "MPID") : null);
  return h(
    "table",
    { class: "mm-depth l2-depth" },
    h("thead", {}, h("tr", {}, mpid(), h("th", { class: "r" }, "Size"), h("th", { class: "r" }, "Bid"), h("th", {}, "Ask"), h("th", { class: "r" }, "Size"), mpid())),
    h(
      "tbody",
      {},
      ...Array.from({ length: Math.max(bids.length, asks.length) }, (_, i) =>
        h("tr", {}, venue(bids[i]), size(bids[i]), priced(bids[i], "bid"), priced(asks[i], "ask"), size(asks[i]), venue(asks[i])),
      ),
    ),
  );
}

/** The prints, newest first: green bought at the ask, red sold at the bid. */
export function tapeTable(prints: { time: string; price: number | null; size: number | null; side: string | null }[]): HTMLElement {
  return h(
    "table",
    { class: "mm-book l2-tape-tbl" },
    h("thead", {}, h("tr", {}, h("th", {}, "Time"), h("th", { class: "r" }, "Price"), h("th", { class: "r" }, "Size"))),
    h(
      "tbody",
      {},
      ...prints.map((t) => {
        const side = String(t.side ?? "").toUpperCase();
        const cls = `${side === "BUY" ? "up" : side === "SELL" ? "down" : ""}${(t.size ?? 0) >= BIG_PRINT ? " big" : ""}`;
        return h("tr", { class: cls }, h("td", { class: "dim" }, t.time), h("td", { class: "r" }, px(t.price)), h("td", { class: "r" }, sz(t.size)));
      }),
    ),
  );
}

export function level2Panel(o: {
  symbol: () => string;
  onPricePick?: (price: number) => void;
  initialTab?: Level2Tab;
  onState?: (s: { tab: Level2Tab }) => void;
  /** Only the book and the tape: whose they are stands in the head, and the quote goes behind its "⋯". */
  bare?: boolean;
}) {
  let sym = o.symbol().trim().toUpperCase() || "SPY";
  let tab: Level2Tab = o.initialTab === "l2" || o.initialTab === "ladder" || o.initialTab === "tape" ? o.initialTab : "both";
  let l2Source: L2Source = loadSource();
  let l2Depth: L2Depth = loadDepth(o.bare ? "50" : DEFAULT_DEPTH);
  let paused = false;
  let stopped = false;
  let seq = 0;
  let timer: ReturnType<typeof setInterval> | null = null;
  let reconnectTimer: ReturnType<typeof setTimeout> | null = null;
  let l2Sse: EventSource | null = null;
  let tickCount = 0;
  let quote: NormQuote | null = null;
  let quoteOld: string | null = null;
  let venues: any[] = [];
  let bookSrc = "";
  let bookErr: string | null = null;
  let ticks: any[] = [];
  let ticksSrc = "";
  let ticksErr: string | null = null;

  let schwabConnected = false;
  let schwabReady = false;
  let schwabHasBook = false;
  let schwabHasTicks = false;
  let schwabErr: string | null = null;
  let activeBookProvider: "schwab" | "gateway" | "moomoo" | null = null;

  let gwSse: EventSource | null = null;
  let gwHasBook = false;
  let gwConnected = false;
  let gwSaid: string | null = null;
  let gwTime: number | null = null;
  let gwRest = 0;

  let pressing: ReturnType<typeof setTimeout> | null = null;
  let changedWhilePressing = false;

  const symTitle = h("span", { class: "sym" }, ` · ${sym}`);
  const quoteEl = h("div", { class: "l2-quote" }, h("span", { class: "dim small" }, "Reading quote…"));
  const bookEl = h("div", { class: "l2-book" }, h("p", { class: "dim small" }, "Reading Order Book…"));
  const tapeEl = h("div", { class: "l2-tape" });
  const askj = askjLines(() => sym, () => tab === "ladder" && !stopped && !paused);
  const headEl = h("span", { class: "l2-head" });

  const srcSel = h(
    "select",
    {
      class: "l2-src-sel",
      "aria-label": "Level 2 source",
      onchange: () => {
        const next = srcSel.value;
        if (!isL2Source(next)) return;
        if (next === l2Source) return;
        l2Source = next;
        saveSource(next);
        letGo();
        seq++;
        closeStream();
        closeGateway();
        venues = [];
        ticks = [];
        bookErr = null;
        ticksErr = null;
        schwabConnected = false;
        schwabReady = false;
        schwabHasBook = false;
        schwabHasTicks = false;
        schwabErr = null;
        activeBookProvider = null;
        renderBody();
        if (!paused && !stopped) {
          openSchwabStream(sym, seq);
          void poll(true);
        }
      },
      title: "AUTO: Schwab, then Moomoo's gateway, then Moomoo's web data",
    },
    h("option", { value: "auto" }, "AUTO"),
    h("option", { value: "schwab" }, "SCHWAB"),
    h("option", { value: "gateway" }, "MOOMOO GATEWAY"),
    h("option", { value: "moomoo" }, "MOOMOO"),
  ) as HTMLSelectElement;
  srcSel.value = l2Source;

  const depthSel = h(
    "select",
    {
      class: "l2-depth-sel",
      "aria-label": "Level 2 depth",
      title: "Level 2 rows per side",
      onchange: () => {
        const next = depthSel.value;
        if (!isL2Depth(next) || next === l2Depth) return;
        l2Depth = next;
        saveDepth(next);
        renderBook();
      },
    },
    ...DEPTH_OPTIONS.map((opt) => h("option", { value: opt.value }, opt.label)),
  ) as HTMLSelectElement;
  depthSel.value = l2Depth;

  const tabBtns = (["both", "l2", "ladder", "tape"] as Level2Tab[]).map((t) => {
    const label = t === "both" ? "BOTH" : t === "l2" ? "L2" : t === "ladder" ? "LADDER" : "TAPE";
    const btn = h(
      "button",
      {
        type: "button",
        class: `mini${tab === t ? " on" : ""}`,
        "aria-pressed": String(tab === t),
        onclick: () => {
          tab = t;
          syncTabButtons();
          renderBody();
          o.onState?.({ tab });
        },
      },
      label,
    ) as HTMLButtonElement;
    return [t, btn] as const;
  });

  function syncTabButtons() {
    for (const [t, b] of tabBtns) {
      b.classList.toggle("on", t === tab);
      b.setAttribute("aria-pressed", String(t === tab));
    }
    bookEl.hidden = tab === "tape";
    tapeEl.hidden = tab === "l2" || tab === "ladder";
    askj.now();
    paintHead();
    if (named) named.textContent = tab === "ladder" ? "7 · LADDER" : "7 · QUOTE & L2";
  }

  let bookHead: (Node | string | null)[] = [];
  function paintHead() {
    if (!o.bare) return;
    clear(titleEl, tab === "tape" ? "Tape" : tab === "ladder" ? "Ladder" : "Level 2", symTitle);
    if (tab !== "tape") return clear(headEl, ...bookHead);
    clear(headEl, ticks.length ? num(ticksSrc.split(" ")[0], ticksSrc) : null);
  }

  function applySchwabQuote(targetSym: string, d: any) {
    if (!d || typeof d !== "object") return;
    const prev = quote?.source === "schwab" && quote.symbol === targetSym ? quote : null;
    const last = finite(d.last) ? d.last : (prev?.last ?? null);
    if (last === null) return;
    quote = {
      symbol: targetSym,
      last,
      close: finite(d.close) ? d.close : (finite(d.prev_close) ? d.prev_close : (prev?.close ?? null)),
      open: finite(d.open) ? d.open : (prev?.open ?? null),
      high: finite(d.high) ? d.high : (prev?.high ?? null),
      low: finite(d.low) ? d.low : (prev?.low ?? null),
      volume: finite(d.volume) ? d.volume : (prev?.volume ?? null),
      bid: finite(d.bid) ? d.bid : (prev?.bid ?? null),
      ask: finite(d.ask) ? d.ask : (prev?.ask ?? null),
      bidSize: finite(d.bid_size) ? d.bid_size : (prev?.bidSize ?? null),
      askSize: finite(d.ask_size) ? d.ask_size : (prev?.askSize ?? null),
      changePct: finite(d.change_pct) ? d.change_pct : (finite(d.net_pct) ? d.net_pct : (prev?.changePct ?? null)),
      source: "schwab",
      src: String(d.src ?? "Schwab Streamer (real-time)"),
      ...aged(d),
      live: true,
    };
    renderQuote();
    if (!venues.length) renderBook();
  }

  const aged = (d: any, now = Date.now()) => {
    const at = dataTime(d);
    return { heard: Date.now(), age: finite(d?.age_s) ? d.age_s : at === null ? null : Math.max(0, (now - at) / 1000) };
  };
  /** A quote asked for comes every other turn, so it stands two turns longer than one of this moment. */
  function oldNow(): string | null {
    if (!quote) return null;
    const live = quote.source === "schwab" ? schwabConnected : quote.live;
    const phase = detectInstrumentKind(sym) === "crypto" ? "regular" : (getServerPhase() ?? null);
    const turns = (2 * BOOK_MS) / 1000;
    return oldMark(quote.age, (Date.now() - quote.heard) / 1000, phase, live ? STANDS_S : FRESH_S + turns, live ? Infinity : 3 * turns);
  }
  /** Its stream is gone: Schwab's last book is grey until a new one comes. */
  const bookLost = () => activeBookProvider === "schwab" && !schwabConnected;

  function renderQuote() {
    if (tab === "ladder") renderBook();
    const q = quote;
    quoteOld = oldNow();
    quoteEl.title = "";
    if (!q || !finite(q.last)) {
      const topBid = venues.flatMap((v) => v?.bids ?? []).filter((x: any) => finite(x?.price)).sort((a: any, b: any) => b.price - a.price)[0];
      const topAsk = venues.flatMap((v) => v?.asks ?? []).filter((x: any) => finite(x?.price)).sort((a: any, b: any) => a.price - b.price)[0];
      if (!topBid && !topAsk) {
        return clear(quoteEl, h("div", { class: "l2-q-top" }, h("strong", { class: "sym" }, sym), h("span", { class: "dim small" }, "No live quote yet")));
      }
      return clear(
        quoteEl,
        h("div", { class: "l2-q-top" }, h("strong", { class: "sym" }, sym), h("span", { class: "dim small" }, "L2 Top of Book")),
        h(
          "div",
          { class: "l2-q-stats small" },
          h("span", {}, "Bid ", h("b", { class: "up" }, px(topBid?.price))),
          h("span", {}, "Ask ", h("b", { class: "down" }, px(topAsk?.price))),
        ),
      );
    }
    const base = finite(q.close) && q.close > 0 ? q.close : null;
    const chg = base !== null ? q.last - base : null;
    const pct = finite(q.changePct) ? q.changePct : base !== null && chg !== null ? (chg / base) * 100 : null;
    const cls = chg !== null ? (chg > 0 ? "up" : chg < 0 ? "down" : "") : finite(pct) ? (pct > 0 ? "up" : pct < 0 ? "down" : "") : "";
    const chgText = `${chg !== null ? `${chg >= 0 ? "+" : "-"}${Math.abs(chg).toFixed(q.last < 1 ? 4 : 2)} ` : ""}${pct !== null ? `${pct >= 0 ? "+" : "-"}${Math.abs(pct).toFixed(2)}%` : ""}`.trim();
    const spread = finite(q.bid) && finite(q.ask) && q.ask >= q.bid ? q.ask - q.bid : null;
    const spreadPct = spread !== null && q.last > 0 ? (spread / q.last) * 100 : null;
    const srcLabel = q.source === "schwab" && schwabConnected ? "SCHWAB · WS" : q.source.toUpperCase();
    quoteEl.title = `High ${px(q.high)} · Low ${px(q.low)} · Open ${px(q.open)} · Volume ${volWords(q.volume)} · Previous close ${px(q.close)} · ${srcLabel}`;

    clear(
      quoteEl,
      h(
        "div",
        { class: "l2-q-top" },
        h("span", { class: `l2-q-last ${cls}` }, num(px(q.last), quoteOld ? `${quoteOld}. ${q.src}` : q.src, quoteOld ? "is-old" : "")),
        quoteOld ? h("span", { class: "warn small" }, quoteOld) : null,
        chgText ? h("span", { class: `l2-q-chg ${cls}` }, chgText) : null,
        h("span", { class: "l2-q-src dim" }, q.source === "schwab" && schwabConnected ? h("span", { class: "l2-live-dot", "aria-hidden": "true" }) : null, srcLabel),
      ),
      h(
        "div",
        { class: "l2-q-grid small" },
        h("span", {}, h("span", { class: "dim" }, "H "), px(q.high)),
        h("span", {}, h("span", { class: "dim" }, "L "), px(q.low)),
        h("span", {}, h("span", { class: "dim" }, "O "), px(q.open)),
        h("span", {}, h("span", { class: "dim" }, "Vol "), volWords(q.volume)),
        h("span", {}, h("span", { class: "dim" }, "Prev "), px(q.close)),
        spread !== null
          ? h("span", { title: "Bid-Ask spread" }, h("span", { class: "dim" }, "Spr "), `${spread.toFixed(2)} (${spreadPct?.toFixed(2)}%)`)
          : h("span", {}, h("span", { class: "dim" }, "B/A "), `${px(q.bid)}×${px(q.ask)}`),
      ),
    );
  }

  // A redraw between press and release would lose the click on a price.
  bookEl.addEventListener("pointerdown", (ev) => {
    if ((ev as PointerEvent).button) return;
    letGo();
    pressing = setTimeout(pressDone, PRESS_MS);
    window.addEventListener("pointerup", released);
    window.addEventListener("pointercancel", released);
  });

  function letGo() {
    if (pressing === null) return;
    clearTimeout(pressing);
    pressing = null;
    window.removeEventListener("pointerup", released);
    window.removeEventListener("pointercancel", released);
  }

  function pressDone() {
    letGo();
    if (changedWhilePressing && !stopped) renderBook();
  }

  /** The click comes just after the release. */
  function released() {
    if (pressing !== null) clearTimeout(pressing);
    pressing = setTimeout(pressDone, 0);
  }

  function emptyGateway(): string {
    if (gwSaid) return gwSaid;
    return gwConnected ? `Moomoo's gateway has no Level 2 for ${sym} now` : "Reaching Moomoo's gateway…";
  }

  let ladder = newLadder();
  let ladderSym = "";
  function ladderAt() {
    if (ladderSym !== sym) {
      ladderSym = sym;
      ladder = newLadder();
    }
    return ladder;
  }
  /** As many prices as its room holds. */
  function ladderRows(): number {
    const room = (bookEl.parentElement?.clientHeight ?? 0) - (askj.el.hidden ? 0 : askj.el.offsetHeight) - 60;
    return room > 0 ? Math.max(8, Math.min(60, Math.floor(room / 22))) : LADDER_ROWS;
  }

  function renderBook() {
    changedWhilePressing = pressing !== null;
    if (pressing !== null) return;
    const bids: { price: number; size: number; venue: string }[] = [];
    const asks: { price: number; size: number; venue: string }[] = [];
    for (const v of venues) {
      const ex = activeBookProvider === "gateway" ? "" : String(v?.exchange ?? "?");
      for (const b of v?.bids ?? []) if (finite(b?.price)) bids.push({ price: b.price, size: finite(b.size) ? b.size : 0, venue: ex });
      for (const a of v?.asks ?? []) if (finite(a?.price)) asks.push({ price: a.price, size: finite(a.size) ? a.size : 0, venue: ex });
    }
    bookHead = [];
    bids.sort((a, b) => b.price - a.price || b.size - a.size);
    asks.sort((a, b) => a.price - b.price || b.size - a.size);
    const lim = depthLimit(l2Depth);
    const bRows = bids.slice(0, lim);
    const aRows = asks.slice(0, lim);
    if (!bRows.length && !aRows.length) {
      const b1 = quote?.bid;
      const a1 = quote?.ask;
      const fallback =
        finite(b1) || finite(a1)
          ? h(
              "table",
              { class: "mm-depth l2-depth" },
              h("thead", {}, h("tr", {}, h("th", {}, "L1"), h("th", {}, "Sz"), h("th", { class: "r" }, "Bid"), h("th", {}, "Ask"), h("th", {}, "Sz"), h("th", {}, "L1"))),
              h(
                "tbody",
                {},
                h(
                  "tr",
                  {},
                  h("td", { class: "mm-v" }, quote?.source.toUpperCase() ?? "Q"),
                  h("td", {}, sz(quote?.bidSize)),
                  h("td", { class: "mm-bid up" }, finite(b1) ? h("button", { type: "button", class: "l2-px-btn up", onclick: () => emitPricePick(sym, b1, "bid", o.onPricePick) }, px(b1)) : "—"),
                  h("td", { class: "mm-ask down" }, finite(a1) ? h("button", { type: "button", class: "l2-px-btn down", onclick: () => emitPricePick(sym, a1, "ask", o.onPricePick) }, px(a1)) : "—"),
                  h("td", {}, sz(quote?.askSize)),
                  h("td", { class: "mm-v" }, quote?.source.toUpperCase() ?? "Q"),
                ),
              ),
            )
          : null;
      const emptyMsg =
        l2Source === "schwab"
          ? (schwabErr ? `Schwab L2: ${schwabErr}` : "Schwab L2 book empty (RTH 09:30–16:00 ET)")
          : l2Source === "gateway"
          ? emptyGateway()
          : (bookErr ? `L2: ${bookErr}` : l2Source === "auto" ? "L2 book empty" : "Moomoo L2 book empty");
      clear(bookEl, h("div", { class: "l2-subhead dim small" }, emptyMsg), fallback);
      return paintHead();
    }

    const bidTot = bRows.reduce((s, r) => s + r.size, 0);
    const askTot = aRows.reduce((s, r) => s + r.size, 0);
    const allVenues = [...new Set(venues.map((v) => String(v.exchange ?? "?")).filter(Boolean))];
    const exLine = allVenues.length > 5 ? `${allVenues.slice(0, 5).join(" · ")} +${allVenues.length - 5}` : allVenues.join(" · ");
    const totalDepth = Math.max(bids.length, asks.length);
    const shownDepth = Math.max(bRows.length, aRows.length);
    const depthLabel = shownDepth < totalDepth ? `${shownDepth}/${totalDepth} rows` : `${totalDepth} rows`;
    const cross = activeBookProvider !== "gateway" || !bids[0] || !asks[0] || bids[0].price < asks[0].price ? null : bids[0].price > asks[0].price ? "CROSSED" : "LOCKED";
    const line = activeBookProvider === "gateway" ? `as of ${finite(gwTime) ? clock(new Date(gwTime).toISOString(), true) : "—"}` : exLine;
    const lost = bookLost();
    bookEl.classList.toggle("is-lost", lost);
    if (lost) say("level2.lost", "Schwab's Level 2 stopped. Its last book is drawn grey until a new one comes.", { still: () => el.isConnected && bookLost() });
    const warn = cross
      ? h("span", { class: "warn", title: cross === "CROSSED" ? "The best bid is above the best ask" : "The best bid equals the best ask" }, cross)
      : lost ? h("span", { class: "warn", title: "The last book: Schwab's stream is opened again by itself" }, "● not live") : null;
    if (o.bare) bookHead = [num(activeBookProvider === "gateway" ? "Moomoo gateway" : activeBookProvider === "schwab" ? "Schwab" : "Moomoo", `${bookSrc} · ${line} · ${depthLabel}`), warn, h("span", { class: "l2-imb" }, h("span", {}, `Bids ${volWords(bidTot)}`), h("span", {}, `Asks ${volWords(askTot)}`))];
    const badge =
      activeBookProvider === "gateway"
        ? h("span", { class: "dim" }, h("span", { class: "l2-live-dot", "aria-hidden": "true" }), "MOOMOO GATEWAY")
        : activeBookProvider === "schwab"
        ? h("span", { class: "dim" }, lost ? null : h("span", { class: "l2-live-dot", "aria-hidden": "true" }), lost ? "SCHWAB" : "SCHWAB WS · LIVE")
        : h("span", { class: "dim" }, activeBookProvider === "moomoo" ? "MOOMOO" : "ORDER BOOK (L2)");
    paintHead();
    clear(
      bookEl,
      o.bare
        ? null
        : h(
            "div",
            { class: "l2-subhead small" },
            badge,
            " ",
            num(line, bookSrc),
            warn,
            h("span", { class: "l2-depth-meta" }, depthLabel),
            h("span", { class: "l2-imb" }, `B ${volWords(bidTot)} / A ${volWords(askTot)}`),
          ),
      tab === "ladder"
        ? ladderTable(bids, asks, quote?.last ?? null, px, (price, side) => emitPricePick(sym, price, side, o.onPricePick), ladderAt(), ladderRows(), bookEl.matches(":hover"))
        : bookTable(bRows, aRows, (price, side) => emitPricePick(sym, price, side, o.onPricePick)),
    );
  }

  function renderTape() {
    if (ticksErr && !ticks.length) {
      return clear(tapeEl, h("div", { class: "l2-subhead small dim" }, `Time & Sales: ${ticksErr}`));
    }
    if (!ticks.length) {
      return clear(tapeEl, h("div", { class: "l2-subhead small dim" }, "No recent Time & Sales prints"));
    }
    // As many as its room holds; without a size yet, as many as were always shown.
    const fit = Math.ceil(tapeEl.clientHeight / 20);
    const prints = ticks.slice(0, Math.max(fit, tab === "tape" ? 60 : 30)).map((t) => ({
      time: typeof t.time === "number" ? new Date(t.time * 1000).toISOString().slice(11, 19) : String(t.time ?? "").slice(-8),
      price: t.price,
      size: t.size,
      side: t.side,
    }));
    paintHead();
    clear(
      tapeEl,
      o.bare ? null : h("div", { class: "l2-subhead small" }, h("span", { class: "dim" }, "TIME & SALES"), " ", num(`${ticks.length} prints`, ticksSrc)),
      tapeTable(prints),
    );
  }

  function renderBody() {
    renderQuote();
    renderBook();
    renderTape();
    syncTabButtons();
  }

  function closeStream() {
    if (reconnectTimer !== null) {
      clearTimeout(reconnectTimer);
      reconnectTimer = null;
    }
    if (l2Sse) {
      l2Sse.close();
      l2Sse = null;
    }
  }

  const readsSchwab = () => l2Source === "auto" || l2Source === "schwab";

  function closeGateway() {
    gwSse?.close();
    gwSse = null;
    gwHasBook = false;
    gwConnected = false;
    gwSaid = null;
    gwTime = null;
    gwRest = 0;
  }

  function dropGatewayBook() {
    if (activeBookProvider !== "gateway") return;
    if (!paused) say("level2.lost", "Moomoo's gateway stopped sending Level 2. It is asked again by itself.", { still: () => el.isConnected && !gwHasBook && !venues.length });
    letGo();
    venues = [];
    activeBookProvider = null;
  }

  function openGateway(targetSym: string, mine: number) {
    if (gwSse || gwRest > 0 || stopped || paused || (l2Source !== "auto" && l2Source !== "gateway")) return;
    const ES = (globalThis as any).EventSource;
    if (typeof ES !== "function") return;
    const es: EventSource = new ES(`/api/moomoo/gateway/stream?symbol=${encodeURIComponent(targetSym)}`);
    gwSse = es;
    if (l2Source === "gateway") renderBook();
    es.addEventListener("book", (ev: Event) => {
      if (mine !== seq || gwSse !== es || stopped) return;
      let d: any;
      try {
        d = JSON.parse((ev as MessageEvent).data ?? "{}");
      } catch {
        return;
      }
      const got: any[] = Array.isArray(d.venues) ? d.venues : [];
      gwConnected = Boolean(d.connected);
      gwSaid = d.said ? String(d.said) : null;
      gwHasBook = got.some((v) => v?.bids?.length || v?.asks?.length);
      if (gwHasBook) {
        venues = got;
        gwTime = finite(d.time_ms) ? d.time_ms : null;
        bookSrc = String(d.src ?? "Moomoo's gateway");
        bookErr = null;
        activeBookProvider = "gateway";
      } else dropGatewayBook();
      if (!quote) renderQuote();
      renderBook();
    });
    es.onerror = () => {
      if (gwSse !== es) return;
      closeGateway();
      gwRest = GATEWAY_REST;
      gwSaid = "Moomoo's gateway stream closed, opening it again";
      dropGatewayBook();
      renderBook();
    };
  }

  /** AUTO, while Schwab gives no book: the gateway, with Moomoo's web data until it does. */
  function fillIn(targetSym: string, mine: number) {
    if (!schwabHasBook) openGateway(targetSym, mine);
    void fetchMoomooFallback(targetSym, mine, !schwabHasBook && !gwHasBook, !schwabHasTicks);
  }

  function scheduleReconnect(targetSym: string, mine: number) {
    if (reconnectTimer !== null || stopped || paused || !readsSchwab()) return;
    reconnectTimer = setTimeout(() => {
      reconnectTimer = null;
      if (stopped || paused || mine !== seq || !readsSchwab()) return;
      if (typeof document !== "undefined" && !el.isConnected) return stop();
      openSchwabStream(targetSym, mine);
    }, RECONNECT_MS);
  }

  async function fetchMoomooFallback(targetSym: string, mine: number, needBook: boolean, needTicks: boolean) {
    if (!needBook && !needTicks) return;
    const reqs: Promise<void>[] = [];
    if (needBook) {
      reqs.push(
        get(`/api/moomoo/book?symbol=${encodeURIComponent(targetSym)}`).then((b) => {
          if (mine !== seq || stopped || schwabHasBook || gwHasBook || l2Source === "schwab") return;
          bookErr = errorOf(b) ?? (b.data?.problem ? String(b.data.problem) : null);
          venues = Array.isArray(b.data?.venues) ? b.data.venues : [];
          bookSrc = String(b.data?.src ?? "Moomoo order book");
          activeBookProvider = venues.length ? "moomoo" : null;
          renderQuote();
          renderBook();
        }),
      );
    }
    if (needTicks) {
      reqs.push(
        get(`/api/moomoo/ticks?symbol=${encodeURIComponent(targetSym)}`).then((t) => {
          if (mine !== seq || stopped || schwabHasTicks || l2Source === "schwab") return;
          ticksErr = errorOf(t) ?? (t.data?.problem ? String(t.data.problem) : null);
          ticks = Array.isArray(t.data?.ticks) ? t.data.ticks : [];
          ticksSrc = String(t.data?.src ?? "Moomoo time and sales");
          renderTape();
        }),
      );
    }
    await Promise.all(reqs);
  }

  function openSchwabStream(targetSym: string, mine: number) {
    closeStream();
    schwabReady = false;
    if (!readsSchwab() || stopped || paused) return;
    const ES = (globalThis as any).EventSource;
    if (typeof ES !== "function") return;
    try {
      const es: EventSource = new ES(`/api/schwab/stream?symbol=${encodeURIComponent(targetSym)}&book=1`);
      l2Sse = es;
      es.addEventListener("ready", (ev: Event) => {
        if (mine !== seq || l2Sse !== es || stopped) return;
        schwabReady = true;
        try {
          const d = JSON.parse((ev as MessageEvent).data ?? "{}");
          schwabConnected = Boolean(d.stream_connected);
          schwabErr = d.error ? String(d.error) : null;
          if (d.quote && finite(d.quote.last)) applySchwabQuote(targetSym, d.quote);
          if (Array.isArray(d.book?.venues) && d.book.venues.length) {
            venues = d.book.venues;
            bookSrc = String(d.book.src ?? "Schwab Streamer (NASDAQ + NYSE Level 2)");
            bookErr = null;
            schwabHasBook = true;
            activeBookProvider = "schwab";
            closeGateway();
            renderBook();
          }
          if (Array.isArray(d.recent_trades) && d.recent_trades.length) {
            ticks = d.recent_trades;
            ticksSrc = "Schwab Streamer (Time & Sales)";
            ticksErr = null;
            schwabHasTicks = true;
            renderTape();
          }
          renderQuote();
          if (l2Source === "auto" && (!schwabHasBook || !schwabHasTicks)) {
            fillIn(targetSym, mine);
          } else if (l2Source === "schwab" && !schwabHasBook) {
            renderBook();
          }
        } catch {
        }
      });
      es.addEventListener("quote", (ev: Event) => {
        if (mine !== seq || l2Sse !== es || stopped) return;
        try {
          const d = JSON.parse((ev as MessageEvent).data ?? "{}");
          schwabConnected = true;
          schwabErr = null;
          applySchwabQuote(targetSym, d);
        } catch {
        }
      });
      es.addEventListener("book", (ev: Event) => {
        if (mine !== seq || l2Sse !== es || stopped) return;
        try {
          const d = JSON.parse((ev as MessageEvent).data ?? "{}");
          schwabConnected = true;
          if (Array.isArray(d.venues) && d.venues.length) {
            venues = d.venues;
            bookSrc = String(d.src ?? "Schwab Streamer (NASDAQ + NYSE Level 2)");
            bookErr = null;
            schwabHasBook = true;
            activeBookProvider = "schwab";
            closeGateway();
            renderBook();
          } else if (l2Source === "schwab") {
            venues = [];
            schwabHasBook = false;
            activeBookProvider = null;
            renderBook();
          }
        } catch {
        }
      });
      es.addEventListener("tick", (ev: Event) => {
        if (mine !== seq || l2Sse !== es || stopped) return;
        try {
          const d = JSON.parse((ev as MessageEvent).data ?? "{}");
          if (!finite(d.price)) return;
          schwabConnected = true;
          const next = {
            time: d.time,
            time_ms: d.time_ms,
            price: d.price,
            size: finite(d.size) ? d.size : 0,
            side: d.side ?? "",
          };
          if (!schwabHasTicks) ticks = [next];
          else ticks = [next, ...ticks].slice(0, TICKS_KEPT);
          schwabHasTicks = true;
          ticksSrc = "Schwab Streamer (Time & Sales)";
          ticksErr = null;
          renderTape();
        } catch {
        }
      });
      es.addEventListener("status", (ev: Event) => {
        if (mine !== seq || l2Sse !== es || stopped) return;
        try {
          const d = JSON.parse((ev as MessageEvent).data ?? "{}");
          schwabConnected = Boolean(d.stream_connected);
          schwabErr = d.error ? String(d.error) : null;
          renderQuote();
          renderBook();
          if (l2Source === "auto" && !schwabConnected && (!schwabHasBook || !schwabHasTicks)) {
            fillIn(targetSym, mine);
          }
        } catch {
        }
      });
      es.onerror = () => {
        if (l2Sse === es) {
          es.close();
          l2Sse = null;
        }
        schwabConnected = false;
        schwabReady = true;
        renderQuote();
        renderBook();
        if (l2Source === "auto" && (!schwabHasBook || !schwabHasTicks)) {
          fillIn(targetSym, mine);
        }
        scheduleReconnect(targetSym, mine);
      };
    } catch {
      l2Sse = null;
      schwabConnected = false;
      scheduleReconnect(targetSym, mine);
    }
  }

  async function fetchQuote(targetSym: string, mine: number) {
    async function trySchwab(): Promise<boolean> {
      const r = await get(`/api/schwab/quote?symbol=${encodeURIComponent(targetSym)}`);
      if (mine !== seq || stopped) return true;
      if (!errorOf(r) && finite(r.data?.last)) {
        const d = r.data;
        quote = {
          symbol: targetSym,
          last: d.last,
          close: finite(d.close) ? d.close : null,
          open: finite(d.open) ? d.open : null,
          high: finite(d.high) ? d.high : null,
          low: finite(d.low) ? d.low : null,
          volume: finite(d.volume) ? d.volume : null,
          bid: finite(d.bid) ? d.bid : null,
          ask: finite(d.ask) ? d.ask : null,
          bidSize: finite(d.bid_size) ? d.bid_size : null,
          askSize: finite(d.ask_size) ? d.ask_size : null,
          changePct: finite(d.change_pct) ? d.change_pct : null,
          source: "schwab",
          src: d.src ?? "Schwab quote",
          ...aged(d, r.serverNow),
          live: false,
        };
        renderQuote();
        return true;
      }
      return false;
    }

    async function tryMoomoo(): Promise<boolean> {
      const m = await get(`/api/moomoo/live?symbol=${encodeURIComponent(targetSym)}`);
      if (mine !== seq || stopped) return true;
      const mq = m.data?.quote;
      if (!errorOf(m) && mq && finite(mq.last)) {
        quote = {
          symbol: targetSym,
          last: mq.last,
          close: finite(mq.prev_close) ? mq.prev_close : null,
          open: finite(mq.open) ? mq.open : null,
          high: finite(mq.high) ? mq.high : null,
          low: finite(mq.low) ? mq.low : null,
          volume: finite(mq.volume) ? mq.volume : null,
          bid: null,
          ask: null,
          bidSize: null,
          askSize: null,
          changePct: finite(mq.change_pct) ? mq.change_pct : null,
          source: "moomoo",
          src: m.data?.src ?? "Moomoo live socket",
          ...aged(mq, m.serverNow),
          live: true,
        };
        renderQuote();
        return true;
      }
      return false;
    }

    async function tryWebull(): Promise<boolean> {
      const wb = await get(`/api/webull/quotes?symbols=${encodeURIComponent(targetSym)}`);
      if (mine !== seq || stopped) return true;
      const wq = Array.isArray(wb.data?.quotes) ? wb.data.quotes[0] : null;
      if (!errorOf(wb) && wq && finite(wq.last)) {
        quote = {
          symbol: targetSym,
          last: wq.last,
          close: finite(wq.close) ? wq.close : null,
          open: finite(wq.open) ? wq.open : null,
          high: finite(wq.high) ? wq.high : null,
          low: finite(wq.low) ? wq.low : null,
          volume: finite(wq.volume) ? wq.volume : null,
          bid: finite(wq.bid) ? wq.bid : null,
          ask: finite(wq.ask) ? wq.ask : null,
          bidSize: finite(wq.bid_size) ? wq.bid_size : null,
          askSize: finite(wq.ask_size) ? wq.ask_size : null,
          changePct: finite(wq.change_ratio) ? wq.change_ratio * 100 : null,
          source: "webull",
          src: wq.src ?? "Webull snapshot",
          ...aged(wq, wb.serverNow),
          live: false,
        };
        renderQuote();
        return true;
      }
      return false;
    }

    async function tryAlpaca(): Promise<boolean> {
      const a = await get(`/api/alpaca/quotes?symbols=${encodeURIComponent(targetSym)}`);
      if (mine !== seq || stopped) return true;
      const list: any[] = !errorOf(a) && Array.isArray(a.data?.quotes) ? a.data.quotes : [];
      const aq = list.find((x) => String(x?.symbol ?? "").toUpperCase() === targetSym) ?? list[0];
      if (aq && finite(aq.last)) {
        quote = {
          symbol: targetSym,
          last: aq.last,
          close: finite(aq.close) ? aq.close : null,
          open: finite(aq.open) ? aq.open : null,
          high: finite(aq.high) ? aq.high : null,
          low: finite(aq.low) ? aq.low : null,
          volume: finite(aq.volume) ? aq.volume : null,
          bid: finite(aq.bid) ? aq.bid : null,
          ask: finite(aq.ask) ? aq.ask : null,
          bidSize: finite(aq.bid_size) ? aq.bid_size : null,
          askSize: finite(aq.ask_size) ? aq.ask_size : null,
          changePct: finite(aq.change_ratio) ? aq.change_ratio * 100 : null,
          source: "alpaca",
          src: aq.src ?? "Alpaca snapshot",
          ...aged(aq, a.serverNow),
          live: a.data?.stream_connected === true,
        };
        renderQuote();
        return true;
      }
      return false;
    }

    if (l2Source === "schwab") {
      await trySchwab();
      return;
    }
    const active = getActiveBroker();
    const order =
      l2Source === "moomoo" || l2Source === "gateway"
        ? ([tryMoomoo, tryAlpaca, tryWebull] as const)
        : active === "alpaca"
          ? ([tryAlpaca, tryWebull, tryMoomoo] as const)
          : active === "schwab"
            ? ([trySchwab, tryAlpaca, tryMoomoo, tryWebull] as const)
            : active === "moomoo"
              ? ([tryMoomoo, tryAlpaca, tryWebull] as const)
              : active === "ibkr"
                ? ([] as const)
                : ([tryWebull, tryAlpaca, tryMoomoo] as const);
    for (const attempt of order) {
      if (await attempt()) return;
    }

    const fb = await get(`/api/quotes?symbols=${encodeURIComponent(targetSym)}`);
    if (mine !== seq || stopped) return;
    const qMap = fb.data?.quotes?.[targetSym];
    if (!errorOf(fb) && qMap && finite(qMap.shown ?? qMap.last)) {
      quote = {
        symbol: targetSym,
        last: qMap.shown ?? qMap.last,
        close: finite(qMap.close) ? qMap.close : null,
        open: finite(qMap.open) ? qMap.open : null,
        high: finite(qMap.high) ? qMap.high : null,
        low: finite(qMap.low) ? qMap.low : null,
        volume: finite(qMap.volume) ? qMap.volume : null,
        bid: finite(qMap.bid) ? qMap.bid : null,
        ask: finite(qMap.ask) ? qMap.ask : null,
        bidSize: null,
        askSize: null,
        changePct: finite(qMap.change_pct) ? qMap.change_pct : null,
        source: String(qMap.source ?? "quote"),
        src: String(qMap.src ?? "terminal quote"),
        ...aged(null),
        live: false,
      };
      return renderQuote();
    }
    renderQuote();
  }

  async function poll(forceQuote = false) {
    if (stopped || paused || (typeof document !== "undefined" && document.hidden)) return;
    const mine = seq;
    const targetSym = sym;
    tickCount++;
    if (gwRest > 0) gwRest--;
    const tasks: Promise<unknown>[] = [];
    if (l2Source === "moomoo" || l2Source === "gateway") {
      openGateway(targetSym, mine);
      tasks.push(fetchMoomooFallback(targetSym, mine, l2Source === "moomoo", true));
      if (forceQuote || tickCount % 2 === 1) tasks.push(fetchQuote(targetSym, mine));
    } else if (l2Source === "schwab") {
      if (!quote && !schwabConnected && (forceQuote || tickCount % 2 === 1)) {
        tasks.push(fetchQuote(targetSym, mine));
      }
    } else {
      const waitForSse = Boolean(l2Sse && !schwabReady && forceQuote);
      if (!waitForSse) {
        if (l2Sse && !schwabReady) schwabReady = true;
        if (!schwabHasBook || !schwabHasTicks) fillIn(targetSym, mine);
        if (!schwabConnected && (forceQuote || tickCount % 2 === 1)) tasks.push(fetchQuote(targetSym, mine));
      }
    }
    await Promise.all(tasks);
  }

  const startTimer = () => {
    if (timer !== null) return;
    timer = setInterval(() => {
      if (typeof document === "undefined" || typeof window === "undefined" || (!el.isConnected && tickCount > 0)) return stop();
      if (oldNow() !== quoteOld) renderQuote();
      void poll();
    }, BOOK_MS);
  };

  function show(nextSym: string) {
    const s = nextSym.trim().toUpperCase();
    if (!s) return;
    if (s !== sym) {
      sym = s;
      letGo();
      seq++;
      closeStream();
      closeGateway();
      quote = null;
      venues = [];
      ticks = [];
      bookErr = null;
      ticksErr = null;
      schwabConnected = false;
      schwabHasBook = false;
      schwabHasTicks = false;
      schwabErr = null;
      activeBookProvider = null;
      clear(symTitle, ` · ${sym}`);
      renderBody();
      if (!paused && !stopped) {
        openSchwabStream(sym, seq);
        void poll(true);
      }
    }
  }

  function stop() {
    stopped = true;
    askj.stop();
    letGo();
    seq++;
    closeStream();
    closeGateway();
    if (timer !== null) clearInterval(timer);
    timer = null;
  }

  const tools = [srcSel, depthSel, ...tabBtns.map(([, b]) => b)];
  const el = o.bare
    ? wpanel(7, "", "level2", [headEl, fold([h("div", { class: "l2-away" }, quoteEl), ...tools], "Level 2").el], bookEl, askj.el, tapeEl)
    : wpanel(7, "QUOTE & L2", "level2", tools, quoteEl, bookEl, askj.el, tapeEl);
  const titleEl = el.querySelector<HTMLElement>("#wp-level2")!;
  const named = Array.from(titleEl.childNodes).find((n) => /QUOTE & L2/.test(n.textContent ?? ""));
  if (!o.bare) titleEl.append(symTitle);
  syncTabButtons();
  openSchwabStream(sym, seq);
  void poll(true);
  startTimer();

  return {
    el,
    ready: Promise.resolve(),
    symbol: () => sym,
    show,
    stop,
    setPaused: (on: boolean) => {
      paused = on;
      if (on) {
        closeStream();
        closeGateway();
        dropGatewayBook();
        renderBook();
        if (timer !== null) clearInterval(timer);
        timer = null;
      } else if (!stopped) {
        openSchwabStream(sym, seq);
        startTimer();
        void poll(true);
      }
    },
    state: () => ({ tab }),
  };
}
