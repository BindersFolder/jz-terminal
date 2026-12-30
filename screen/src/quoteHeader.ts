import { h, num } from "./ui";
import { inSessionSpan, lastText, sessionLabel } from "./watchrow";
import { formatRelVol, relVolTier } from "./chartdata";

const finite = (v: unknown): v is number => typeof v === "number" && Number.isFinite(v);

function vol(v: number): string {
  if (v >= 1e9) return `${(v / 1e9).toFixed(2)}B`;
  if (v >= 1e6) return `${(v / 1e6).toFixed(2)}M`;
  return Math.round(v).toLocaleString("en-US");
}

function move(now: number, base: number): HTMLElement {
  const d = now - base;
  const pct = (d / base) * 100;
  const cls = d > 0 ? "up" : d < 0 ? "down" : "";
  const sign = d > 0 ? "+" : d < 0 ? "-" : "";
  return h("span", { class: `qh-chg ${cls}` }, `${d > 0 ? "▲" : d < 0 ? "▼" : "■"} ${sign}${Math.abs(d).toFixed(2)} ${sign}${Math.abs(pct).toFixed(2)}%`);
}

const STATS: [string, string, (v: number) => string][] = [
  ["High", "high", lastText],
  ["Low", "low", lastText],
  ["Vol", "volume", vol],
  ["Open", "open", lastText],
  ["Prev close", "prev_close", lastText],
  ["52w high", "week52_high", lastText],
  ["52w low", "week52_low", lastText],
];

/**
 * The symbol in view: big last and change against the previous close, the extended session's
 * own price under it (only a trade from the session now running), and the stats the quote carries.
 * A stat the quote lacks stays blank.
 */
export function quoteHeader(q: any, phase: string | null | undefined, now = Date.now()): HTMLElement {
  const src = q?.src ? String(q.src) : null;
  const label = sessionLabel(phase);
  const regular = finite(q?.regular_last) ? q.regular_last : null;
  const big = label && regular !== null ? regular : finite(q?.last) ? q.last : regular;
  const prev = finite(q?.prev_close) && q.prev_close > 0 ? q.prev_close : null;
  let session: HTMLElement | null = null;
  if (label) {
    const ext = finite(q?.last) && regular !== null && regular > 0 && q.last !== regular && inSessionSpan(q?.trade_time, phase, now) ? q.last : null;
    session = ext === null ? h("div", { class: "qh-session dim" }, `${label} —`) : h("div", { class: "qh-session" }, `${label} `, num(lastText(ext), src), " ", move(ext, regular!));
  }
  const change = big !== null && prev !== null ? move(big, prev) : null;
  return h(
    "div",
    { class: "quote-header" },
    h("div", { class: "qh-main" }, h("span", { class: "qh-last" }, big !== null ? num(lastText(big), src) : "—"), " ", change, session),
    h(
      "dl",
      { class: "qh-stats" },
      ...STATS.map(([name, key, fmt]) =>
        h(
          "div",
          { "data-stat": name },
          h("dt", { class: "label" }, name),
          h(
            "dd",
            {},
            finite(q?.[key]) ? num(fmt(q[key]), src) : h("span", { class: "num" }, ""),
            key === "volume" && finite(q?.volume) && finite(q?.rel_vol)
              ? h("span", { class: `qh-rvol cv-rvol-${relVolTier(q.rel_vol)}`, title: finite(q?.avg_vol_20d) ? `Relative volume vs ${vol(q.avg_vol_20d)} avg` : "Relative volume" }, formatRelVol(q.rel_vol))
              : null,
          ),
        ),
      ),
    ),
  );
}
