import { getWithin, errorOf } from "./api";
import { dataTime, FRESH_S, oldWords, priceTime, quoteMark, STANDS_S } from "./chartdata";
import { quoteHeader } from "./quoteHeader";
import { detectInstrumentKind, getServerPhase, tradingHoursBadge } from "./tradinghours";
import { clear, fold, h } from "./ui";
import { lastText } from "./watchrow";

/** Nothing heard for this long: the price shown stopped. */
const SILENT_S = 10;
const WAIT_MS = 4000;
const EVERY_MS = { regular: 1000, around: 1500, closed: 60_000 };

const pos = (x: unknown): number | null => (typeof x === "number" && Number.isFinite(x) && x > 0 ? x : null);

/** A last price with the day's figures, as the quote header reads them, and when it was heard (this browser's clock). */
interface Priced {
  q: any;
  phase: string;
  at: number;
  /** Seconds a price may stand unchanged. */
  stands: number;
}

/** When Schwab's stream last gave a price. Between two of them the program answers with one it asked for. */
let streamed = -Infinity;

async function fromSchwab(symbol: string): Promise<Priced | null> {
  const r = await getWithin(`/api/schwab/quote?symbol=${encodeURIComponent(symbol)}`, WAIT_MS);
  const q = r.data;
  if (errorOf(r) || q?.problem || String(q?.symbol ?? symbol).toUpperCase() !== symbol || pos(q?.last ?? q?.regular_last) === null) return null;
  const at = Date.now();
  if (q.stream_connected === true) streamed = at;
  return { q: { ...q, last: q.last ?? q.regular_last }, phase: String(q.phase ?? getServerPhase() ?? ""), at, stands: at - streamed < STANDS_S * 1000 ? STANDS_S : FRESH_S };
}

async function fromAlpaca(symbol: string): Promise<Priced | null> {
  const coin = detectInstrumentKind(symbol) === "crypto";
  const phase = coin ? "regular" : (getServerPhase() ?? "");
  const r = await getWithin(`/api/alpaca/quotes?symbols=${encodeURIComponent(symbol)}${phase === "night" ? "&overnight=true" : ""}`, WAIT_MS);
  const row = (Array.isArray(r.data?.quotes) ? r.data.quotes : []).find((x: any) => String(x?.symbol ?? "").toUpperCase() === symbol);
  if (errorOf(r) || pos(row?.last) === null) return null;
  // With no time of its own there is no age to tell.
  const time = dataTime(row);
  const age_s = time ? Math.max(0, (Date.now() - time) / 1000) : 0;
  return { q: { ...row, prev_close: row.close, realtime: true, age_s }, phase, at: Date.now(), stands: coin || r.data.stream_connected === true ? STANDS_S : FRESH_S };
}

/**
 * The order column's price: large, with the day's change under it, and the day's figures and hours on a press.
 * From the ticket's own broker's market data where that is Alpaca, else Schwab's; the other one when it gives none.
 */
export function ticketPrice(o: { symbol: () => string; broker: () => string; changed: () => void }) {
  const hours = tradingHoursBadge(o.symbol);
  const last = h("span", { class: "qt-last num" }, "–");
  const chg = h("span", { class: "qt-chg num" });
  const mark = h("span", { class: "qt-old" });
  let shown: Priced | null = null;
  let of = "";
  let turn = 0;
  let asked = 0;
  let busy = false;
  let gone = false;

  // Its button lies over the price: css hides the dots.
  const figures = h("div", { class: "qt-figs" });
  const day = fold([hours.el, figures], "Day's figures");
  const el = h("div", { class: "qt-price" }, last, h("div", { class: "qt-day-chg" }, mark, chg), day.el);
  const drawFigures = () => clear(figures, shown ? quoteHeader(shown.q, shown.phase) : null);
  day.el.addEventListener("click", drawFigures, true);

  const ageNow = (p: Priced): number | null => (typeof p.q.age_s === "number" ? p.q.age_s + (Date.now() - p.at) / 1000 : null);
  const markNow = (p: Priced): string | null => {
    const unheard = (Date.now() - p.at) / 1000;
    const age = ageNow(p);
    return quoteMark({ ...p.q, age_s: age !== null && age <= p.stands ? 0 : age }, p.phase) ?? (unheard > Math.max(SILENT_S, everyMs() / 500) ? oldWords(unheard) : null);
  };
  const everyMs = () => {
    if (detectInstrumentKind(of) === "crypto") return EVERY_MS.around;
    const phase = shown?.phase || getServerPhase();
    return phase === "regular" ? EVERY_MS.regular : phase === "pre" || phase === "post" || phase === "night" ? EVERY_MS.around : EVERY_MS.closed;
  };

  const paint = () => {
    const px = shown ? pos(shown.q.last) : null;
    const prev = shown ? pos(shown.q.prev_close) : null;
    const old = shown ? markNow(shown) : null;
    const words = px === null ? "–" : lastText(px);
    if (last.textContent !== words) last.textContent = words;
    const d = px !== null && prev !== null ? px - prev : null;
    const sign = d === null ? "" : d < 0 ? "−" : "+";
    const change = d === null ? "" : `${sign}${lastText(Math.abs(d))} ${sign}${Math.abs((d / prev!) * 100).toFixed(2)}%`;
    if (chg.textContent !== change) chg.textContent = change;
    chg.className = `qt-chg num ${d === null || d === 0 ? "" : d > 0 ? "up" : "down"}`;
    const said = old ?? (shown ? priceTime(ageNow(shown), shown.phase, shown.stands) : null) ?? "";
    if (mark.textContent !== said) mark.textContent = said;
    mark.classList.toggle("is-time", old === null);
    el.classList.toggle("price-old", old !== null);
    if (day.el.classList.contains("more")) drawFigures();
  };

  const read = async () => {
    const symbol = of;
    const mine = ++turn;
    asked = Date.now();
    busy = true;
    const alpacaFirst = o.broker() === "alpaca" || detectInstrumentKind(symbol) === "crypto";
    const [first, second] = alpacaFirst ? [fromAlpaca, fromSchwab] : [fromSchwab, fromAlpaca];
    const got = (await first(symbol)) ?? (await second(symbol));
    if (gone || mine !== turn) return;
    busy = false;
    if (got) shown = got;
    paint();
    o.changed();
  };
  // Painted each time, so a price that stops says so, whatever became of its read. Off the page nothing is asked for.
  const timer = setInterval(() => {
    if (typeof document === "undefined" || document.hidden || !el.isConnected) return;
    const was = el.classList.contains("price-old");
    paint();
    if (was !== el.classList.contains("price-old")) o.changed();
    if (Date.now() - asked >= (busy ? 2 * WAIT_MS + 1000 : everyMs())) void read();
  }, 500);

  return {
    el,
    /** The price shown, and whether it is marked as old. */
    now: (): { price: number; old: boolean } | null => (shown ? { price: shown.q.last, old: markNow(shown) !== null } : null),
    /** To be called when the symbol or the broker may have changed. */
    update() {
      hours.update(o.symbol());
      const key = o.symbol();
      if (key === of) return;
      of = key;
      shown = null;
      paint();
      void read();
    },
    dispose() {
      gone = true;
      clearInterval(timer);
      hours.dispose();
    },
  };
}
