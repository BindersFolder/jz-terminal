import { get, errorOf } from "../api";
import { volumeWords } from "../chartdata";
import { price } from "../fmt";
import { detectInstrumentKind, tradingHoursBadge } from "../tradinghours";
import { clear, h, note, wpanel } from "../ui";

const QUOTES_POLL_MS = 20_000;

function compactCap(n: unknown): string {
  if (typeof n !== "number" || !Number.isFinite(n) || n <= 0) return "—";
  if (n >= 1e12) return `${(n / 1e12).toFixed(2)}T`;
  if (n >= 1e9) return `${(n / 1e9).toFixed(2)}B`;
  if (n >= 1e6) return `${(n / 1e6).toFixed(2)}M`;
  if (n >= 1e3) return `${(n / 1e3).toFixed(1)}K`;
  return String(Math.round(n));
}

function fmtOptPx(v: unknown): string {
  return typeof v === "number" && Number.isFinite(v) && v > 0 ? price(v) : "—";
}

export function renderQuotesCard(
  host: HTMLElement,
  initialSymbol: string,
): { show: (sym: string) => void; currentSymbol: () => string; stop: () => void } {
  let sym = initialSymbol.trim().toUpperCase() || "SPY";
  let stopped = false;
  let seq = 0;
  let lastData: any = null;
  const badge = tradingHoursBadge(() => sym, { compact: true });
  const body = h("div", { class: "qcard" });
  clear(host, body);

  const paint = () => {
    const d = lastData;
    const q = d?.quote ?? null;
    if (!q) {
      clear(body, h("div", { class: "qcard-top" }, h("strong", {}, sym), badge.el, h("span", { class: "dim small" }, "Loading quote…")));
      return;
    }
    const last = typeof q.last === "number" && Number.isFinite(q.last) ? q.last : null;
    const prev = typeof q.close === "number" && Number.isFinite(q.close) ? q.close : null;
    const chg = typeof q.net_change === "number" ? q.net_change : last !== null && prev !== null && prev > 0 ? last - prev : null;
    const pct = typeof q.net_pct === "number" ? q.net_pct : chg !== null && prev !== null && prev > 0 ? (chg / prev) * 100 : null;
    const tone = chg === null || chg === 0 ? "" : chg > 0 ? "up" : "down";
    const bid = typeof q.bid === "number" && q.bid > 0 ? q.bid : null;
    const ask = typeof q.ask === "number" && q.ask > 0 ? q.ask : null;
    const spread = bid !== null && ask !== null && ask >= bid ? ask - bid : null;
    const kv = (k: string, v: string) => h("div", { class: "qcard-kv" }, h("span", { class: "k" }, k), h("span", { class: "v" }, v));
    clear(
      body,
      h(
        "div",
        { class: "qcard-top" },
        h("strong", {}, `${d.symbol ?? sym}${d.name ? ` · ${d.name}` : ""}`),
        h("span", { class: `qcard-price ${tone}` }, last !== null ? price(last) : "—"),
        chg !== null
          ? h(
              "span",
              { class: tone },
              `${chg >= 0 ? "+" : ""}${chg.toFixed(Math.abs(last ?? 1) < 1 ? 4 : 2)}${pct !== null ? ` (${pct >= 0 ? "+" : ""}${pct.toFixed(2)}%)` : ""}`,
            )
          : null,
        badge.el,
        q.src ? h("span", { class: "dim small" }, String(q.src)) : null,
      ),
      h(
        "div",
        { class: "qcard-grid" },
        kv("High", fmtOptPx(q.high)),
        kv("Low", fmtOptPx(q.low)),
        kv("Open", fmtOptPx(q.open)),
        kv("Prev Close", fmtOptPx(q.close)),
        kv("Bid × Ask", bid !== null || ask !== null ? `${bid !== null ? price(bid) : "—"} × ${ask !== null ? price(ask) : "—"}` : "—"),
        kv("Spread", spread !== null ? spread.toFixed(spread < 0.1 ? 4 : 2) : "—"),
        kv("Volume", typeof q.volume === "number" && q.volume > 0 ? volumeWords(q.volume) : "—"),
        kv("Avg Vol", typeof d.avg_volume === "number" ? volumeWords(d.avg_volume) : "—"),
        kv("52W High", fmtOptPx(q.high_52w ?? d.high_52w)),
        kv("52W Low", fmtOptPx(q.low_52w ?? d.low_52w)),
        kv("Mkt Cap", compactCap(d.market_cap)),
        kv("Float", compactCap(d.float_shares)),
        kv("Exchange", d.exchange ? String(d.exchange) : d.sec_type ? String(d.sec_type) : "—"),
      ),
    );
  };

  const load = async () => {
    if (stopped || (typeof document !== "undefined" && document.hidden)) return;
    const mine = ++seq;
    const secType = detectInstrumentKind(sym) === "crypto" ? "CRYPTO" : "STK";
    const r = await get(`/api/market/info?symbol=${encodeURIComponent(sym)}&sec_type=${secType}`);
    if (stopped || mine !== seq) return;
    const err = errorOf(r);
    if (err) {
      if (!lastData) clear(body, note(err, "warn"));
      return;
    }
    lastData = r.data;
    badge.update(sym);
    paint();
  };

  const show = (nextSym: string) => {
    const clean = nextSym.trim().toUpperCase();
    if (!clean) return;
    if (clean === sym && lastData) return;
    sym = clean;
    lastData = null;
    badge.update(sym);
    paint();
    void load();
  };

  paint();
  void load();
  const timer = setInterval(() => {
    if (!host.isConnected) return stop();
    void load();
  }, QUOTES_POLL_MS);

  function stop() {
    if (stopped) return;
    stopped = true;
    clearInterval(timer);
    badge.dispose();
  }

  return { show, currentSymbol: () => sym, stop };
}

export function quotesPanel(opts: { symbol: string; onSymbol?: (sym: string) => void }) {
  const host = h("div", { class: "ws-quotes-host" });
  const el = wpanel(11, "QUOTES", "quotes", [], host);
  const qc = renderQuotesCard(host, opts.symbol);
  return {
    el,
    show: (s: string) => qc.show(s),
    currentSymbol: () => qc.currentSymbol(),
    stop: () => qc.stop(),
  };
}
