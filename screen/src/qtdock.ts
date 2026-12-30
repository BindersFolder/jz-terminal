import { errorOf, get, post } from "./api";
import { toEpochSec, type OhlcBar } from "./qtseries";
import { renderAlertsTab } from "./qtalerts";
import { renderIndicatorEditorTab, type CustomIndicatorDef } from "./qtcustom";
import { renderQuasiStopsTab } from "./quasistops";
import { clear, h } from "./ui";

export interface QtDockSyncCtx {
  bars: readonly OhlcBar[];
  source: string;
  range: string;
  size: string;
  tfLabel?: string;
  ext: boolean;
  symbol: string;
  span: string;
}

export interface BacktestTrade {
  side: string;
  entryTime: number;
  exitTime: number;
  entryPrice: number;
  exitPrice: number;
  qty: number;
  pnl: number;
  pnlPct: number;
  bars: number;
  entryReason?: string;
  exitReason?: string;
}

export interface SeasonalYear {
  year: number;
  points: { doy: number; pct: number }[];
  total: number | null;
  complete: boolean;
}

export interface SeasonalMonthlyRow {
  year: number;
  months: (number | null)[];
  total: number | null;
}

export interface SeasonalMonthAvg {
  avg: number;
  upPct: number;
  n: number;
}

export interface SeasonalsResult {
  years: SeasonalYear[];
  monthly: SeasonalMonthlyRow[];
  average: { doy: number; pct: number }[];
  monthAvg: (SeasonalMonthAvg | null)[];
  completeYears: number;
}

const SEASONAL_PALETTE = [
  "#2962ff",
  "#ff9800",
  "#e91e63",
  "#00bcd4",
  "#8bc34a",
  "#9c27b0",
  "#795548",
  "#607d8b",
  "#cddc39",
  "#3f51b5",
];

const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

export const EXAMPLE_STRATEGIES: Record<string, Record<string, unknown>> = {
  "EMA cross (9/21)": {
    indicators: {
      fast: { id: "ema", params: { length: 9 } },
      slow: { id: "ema", params: { length: 21 } },
    },
    entryLong: [{ left: "fast", op: "crossesAbove", right: "slow" }],
    exitLong: [{ left: "fast", op: "crossesBelow", right: "slow" }],
  },
  "RSI mean reversion (30/55)": {
    indicators: { rsi: { id: "rsi", params: { length: 14 } } },
    entryLong: [{ left: "rsi", op: "crossesAbove", right: 30 }],
    exitLong: [{ left: "rsi", op: "crossesAbove", right: 55 }],
    stopLossPct: 8,
  },
  "Supertrend follow": {
    indicators: {
      st: { id: "supertrend", params: { atrLength: 10, factor: 3 }, output: "direction" },
    },
    entryLong: [{ left: "st", op: "<", right: 0 }],
    exitLong: [{ left: "st", op: ">", right: 0 }],
  },
  "MACD + 200 EMA trend filter": {
    indicators: {
      macd: { id: "macd", params: {} },
      trend: { id: "ema", params: { length: 200 } },
    },
    entryLong: [
      { left: "macd.macd", op: "crossesAbove", right: "macd.signal" },
      { left: "close", op: ">", right: "trend" },
    ],
    exitLong: [{ left: "macd.macd", op: "crossesBelow", right: "macd.signal" }],
  },
  "Bollinger breakout": {
    indicators: { bb: { id: "bb", params: { length: 20, mult: 2 } } },
    entryLong: [{ left: "close", op: "crossesAbove", right: "bb.upper" }],
    exitLong: [{ left: "close", op: "crossesBelow", right: "bb.basis" }],
    trailingStopPct: 10,
  },
};

function dayOfYear(sec: number): number {
  const d = new Date(sec * 1000);
  return (
    Math.floor(
      (Date.UTC(d.getUTCFullYear(), d.getUTCMonth(), d.getUTCDate()) - Date.UTC(d.getUTCFullYear(), 0, 1)) /
        86_400_000,
    ) + 1
  );
}

export function computeSeasonals(bars: readonly OhlcBar[]): SeasonalsResult {
  const norm = bars
    .map((b) => ({ sec: toEpochSec(b.time), open: b.open, close: b.close }))
    .filter((b) => Number.isFinite(b.sec) && Number.isFinite(b.open) && Number.isFinite(b.close))
    .sort((a, b) => a.sec - b.sec);

  const byYear = new Map<number, typeof norm>();
  for (const b of norm) {
    const y = new Date(b.sec * 1000).getUTCFullYear();
    const list = byYear.get(y);
    if (list) list.push(b);
    else byYear.set(y, [b]);
  }

  const yearsList = [...byYear.keys()].sort((a, b) => a - b);
  const thisYear = new Date().getUTCFullYear();
  const years: SeasonalYear[] = [];
  const monthly: SeasonalMonthlyRow[] = [];

  yearsList.forEach((y, k) => {
    const rows = byYear.get(y)!;
    const prevRows = k > 0 && yearsList[k - 1] === y - 1 ? byYear.get(y - 1)! : null;
    const prevClose = prevRows ? prevRows[prevRows.length - 1].close : null;
    const base = prevClose ?? rows[0].open;
    const points = rows.map((b) => ({
      doy: dayOfYear(b.sec),
      pct: base > 0 ? (b.close / base - 1) * 100 : 0,
    }));
    const lastRow = rows[rows.length - 1];
    const complete = y !== thisYear && prevClose !== null && !!lastRow && dayOfYear(lastRow.sec) > 350;
    const total = points.length ? points[points.length - 1].pct : null;
    years.push({ year: y, points, total, complete });

    const months: (number | null)[] = new Array(12).fill(null);
    let last = base;
    for (let m = 0; m < 12; m++) {
      const inMonth = rows.filter((b) => new Date(b.sec * 1000).getUTCMonth() === m);
      if (!inMonth.length) continue;
      const close = inMonth[inMonth.length - 1].close;
      months[m] = last > 0 ? (close / last - 1) * 100 : 0;
      last = close;
    }
    monthly.push({ year: y, months, total });
  });

  const done = years.filter((y) => y.complete);
  const average: { doy: number; pct: number }[] = [];
  if (done.length) {
    const sampled = done.map((y) => {
      const out = new Array<number>(367).fill(0);
      let i = 0;
      let cur = 0;
      for (let d = 1; d <= 366; d++) {
        while (i < y.points.length && y.points[i].doy <= d) cur = y.points[i++].pct;
        out[d] = cur;
      }
      return out;
    });
    for (let d = 1; d <= 366; d++) {
      average.push({ doy: d, pct: sampled.reduce((s, x) => s + x[d], 0) / sampled.length });
    }
  }

  const monthAvg: (SeasonalMonthAvg | null)[] = new Array(12).fill(null).map((_, m) => {
    const vals = monthly.map((r) => r.months[m]).filter((v): v is number => v !== null);
    if (!vals.length) return null;
    return {
      avg: vals.reduce((s, v) => s + v, 0) / vals.length,
      upPct: (vals.filter((v) => v > 0).length / vals.length) * 100,
      n: vals.length,
    };
  });

  return { years, monthly, average, monthAvg, completeYears: done.length };
}

export function tradesCsv(trades: readonly BacktestTrade[]): string {
  const head = "side,entry_time,exit_time,entry_price,exit_price,qty,pnl,pnl_pct,bars,entry_reason,exit_reason";
  const iso = (t: number) => (Number.isFinite(t) ? new Date(t * 1000).toISOString() : "");
  const rows = trades.map((t) =>
    [
      t.side,
      iso(t.entryTime),
      iso(t.exitTime),
      t.entryPrice,
      t.exitPrice,
      t.qty,
      Number(t.pnl).toFixed(2),
      Number(t.pnlPct).toFixed(2),
      t.bars,
      t.entryReason ?? "",
      t.exitReason ?? "",
    ].join(","),
  );
  return [head, ...rows].join("\n");
}

function svgEl(tag: string, attrs: Record<string, string | number> = {}): SVGElement {
  const el = document.createElementNS("http://www.w3.org/2000/svg", tag);
  for (const [k, v] of Object.entries(attrs)) el.setAttribute(k, String(v));
  return el;
}

function buildLineSvg(
  seriesList: { pts: { x: number; y: number }[]; color: string; width?: number; dashed?: boolean }[],
  height = 140,
): SVGElement {
  const W = 600;
  const H = height;
  const pad = 10;
  const svg = svgEl("svg", { viewBox: `0 0 ${W} ${H}`, class: "qt-svg" });
  const allPts = seriesList.flatMap((s) => s.pts);
  if (!allPts.length) return svg;

  let minX = Infinity;
  let maxX = -Infinity;
  let minY = Infinity;
  let maxY = -Infinity;
  for (const p of allPts) {
    if (p.x < minX) minX = p.x;
    if (p.x > maxX) maxX = p.x;
    if (p.y < minY) minY = p.y;
    if (p.y > maxY) maxY = p.y;
  }
  const spanX = Math.max(1e-9, maxX - minX);
  const spanY = Math.max(1e-9, maxY - minY);
  const mapX = (x: number) => pad + ((x - minX) / spanX) * (W - pad * 2);
  const mapY = (y: number) => H - pad - ((y - minY) / spanY) * (H - pad * 2);

  if (minY < 0 && maxY > 0) {
    const y0 = mapY(0);
    svg.appendChild(
      svgEl("line", {
        x1: pad,
        y1: y0.toFixed(1),
        x2: W - pad,
        y2: y0.toFixed(1),
        stroke: "#2d3748",
        "stroke-dasharray": "3 3",
      }),
    );
  }

  for (const s of seriesList) {
    if (s.pts.length < 2) continue;
    const d = s.pts
      .map((p, idx) => `${idx === 0 ? "M" : "L"}${mapX(p.x).toFixed(1)},${mapY(p.y).toFixed(1)}`)
      .join(" ");
    svg.appendChild(
      svgEl("path", {
        d,
        fill: "none",
        stroke: s.color,
        "stroke-width": s.width ?? 1.6,
        ...(s.dashed ? { "stroke-dasharray": "4 3" } : {}),
      }),
    );
  }
  return svg;
}

export type DockTab = "tester" | "seasonals" | "stops" | "alerts" | "editor";

export function createQtDock(
  getCtx: () => QtDockSyncCtx | null,
  opts: { onAddCustomInd?: (def: CustomIndicatorDef) => void } = {},
) {
  let activeTab: DockTab = "tester";
  let lastSync: QtDockSyncCtx | null = null;
  let lastTickPx: number | null = null;
  let stopTabCleanup: (() => void) | null = null;
  let disposed = false;
  let testerReqSeq = 0;
  let seasonalReqSeq = 0;

  let selectedPreset = "EMA cross (9/21)";
  let testerResult: any = null;
  let testerError: string | null = null;
  let testerRunning = false;
  let seasonalYears = 6;
  let customJsonOpen = false;
  let customJsonText = JSON.stringify(EXAMPLE_STRATEGIES[selectedPreset], null, 2);

  const presetSel = h(
    "select",
    { "aria-label": "Strategy preset" },
    ...Object.keys(EXAMPLE_STRATEGIES).map((k) => h("option", { value: k, selected: k === selectedPreset }, k)),
  ) as HTMLSelectElement;
  const capIn = h("input", { type: "number", value: "10000", step: "500", "aria-label": "Initial capital" }) as HTMLInputElement;
  const posIn = h("input", { type: "number", value: "100", step: "5", "aria-label": "Position %" }) as HTMLInputElement;
  const slIn = h("input", { type: "number", value: "0", step: "0.5", "aria-label": "Stop loss %" }) as HTMLInputElement;
  const tpIn = h("input", { type: "number", value: "0", step: "0.5", "aria-label": "Take profit %" }) as HTMLInputElement;
  const trIn = h("input", { type: "number", value: "0", step: "0.5", "aria-label": "Trailing stop %" }) as HTMLInputElement;
  const feeIn = h("input", { type: "number", value: "0.1", step: "0.05", "aria-label": "Fee %" }) as HTMLInputElement;
  const slipIn = h("input", { type: "number", value: "0.05", step: "0.05", "aria-label": "Slippage %" }) as HTMLInputElement;
  const intraSel = h(
    "select",
    { "aria-label": "Intrabar fill assumption" },
    h("option", { value: "worst", selected: true }, "Worst"),
    h("option", { value: "best" }, "Best"),
    h("option", { value: "midpoint" }, "Midpoint"),
  ) as HTMLSelectElement;
  const jsonTa = h("textarea", {
    class: "botcmd-input",
    rows: "4",
    "aria-label": "Custom strategy JSON",
  }) as HTMLTextAreaElement;
  jsonTa.value = customJsonText;

  presetSel.addEventListener("change", () => {
    selectedPreset = presetSel.value;
    const base = EXAMPLE_STRATEGIES[selectedPreset] ?? {};
    customJsonText = JSON.stringify(base, null, 2);
    jsonTa.value = customJsonText;
    if (typeof base.stopLossPct === "number") slIn.value = String(base.stopLossPct);
    else slIn.value = "0";
    if (typeof base.trailingStopPct === "number") trIn.value = String(base.trailingStopPct);
    else trIn.value = "0";
  });

  const bodyEl = h("div", { class: "qt-dock-body" });
  const titleEl = h("strong", {}, "Strategy Tester · Seasonals · All-Session Stops");
  const tabBtns = new Map<DockTab, HTMLButtonElement>();
  const dockEl = h("div", { class: "qt-dock", hidden: true });

  const dockBtn = h(
    "button",
    {
      type: "button",
      class: "mini cv-qt-dock",
      "aria-pressed": "false",
      title: "Strategy Tester, Seasonals & All-Session Quasi Stops",
    },
    "Tester and tools",
  ) as HTMLButtonElement;

  const paintHeader = () => {
    for (const [k, b] of tabBtns) b.setAttribute("aria-pressed", String(k === activeTab));
    const ctx = getCtx() ?? lastSync;
    titleEl.textContent = ctx?.symbol ? `${ctx.symbol} · Tester / Seasonals / Stops` : "Tester / Seasonals / Stops";
  };

  function cleanupTab() {
    stopTabCleanup?.();
    stopTabCleanup = null;
  }

  async function runTester() {
    const ctx = getCtx() ?? lastSync;
    if (!ctx || !ctx.bars.length) {
      testerError = "Load chart bars first before running a strategy.";
      renderTester();
      return;
    }
    let baseStrat: Record<string, unknown>;
    try {
      baseStrat = customJsonOpen ? JSON.parse(jsonTa.value) : structuredClone(EXAMPLE_STRATEGIES[selectedPreset] ?? {});
    } catch (err: any) {
      testerError = `Strategy JSON syntax error: ${err?.message ?? err}`;
      renderTester();
      return;
    }

    const strategy = {
      ...baseStrat,
      name: (baseStrat.name as string) ?? selectedPreset,
      initialCapital: Math.max(100, Number(capIn.value) || 10000),
      positionPct: Math.max(1, Math.min(100, Number(posIn.value) || 100)),
      stopLossPct: Math.max(0, Number(slIn.value) || 0),
      takeProfitPct: Math.max(0, Number(tpIn.value) || 0),
      trailingStopPct: Math.max(0, Number(trIn.value) || 0),
      feePct: Math.max(0, Number(feeIn.value) || 0),
      slippagePct: Math.max(0, Number(slipIn.value) || 0),
      intrabar: intraSel.value || "worst",
    };

    const reqBars = ctx.bars
      .map((b) => ({
        time: typeof b.time === "number" ? b.time : toEpochSec(b.time),
        open: b.open,
        high: b.high,
        low: b.low,
        close: b.close,
        volume: b.volume ?? 0,
      }))
      .filter((b) => Number.isFinite(b.time));

    testerRunning = true;
    testerError = null;
    renderTester();

    const seq = ++testerReqSeq;
    const r = await post("/api/qt/backtest", { bars: reqBars, strategy, with_equity: true, with_quant: true });
    if (disposed || seq !== testerReqSeq) return;
    testerRunning = false;
    const err = errorOf(r);
    if (err) {
      testerError = String(err);
      testerResult = null;
    } else {
      testerResult = r.data;
    }
    renderTester();
  }

  function renderTester() {
    cleanupTab();
    const ctx = getCtx() ?? lastSync;
    const controls = h(
      "div",
      { class: "qt-param-row" },
      h("label", { class: "qt-param" }, "Preset", presetSel),
      h("label", { class: "qt-param" }, "Capital $", capIn),
      h("label", { class: "qt-param" }, "Pos %", posIn),
      h("label", { class: "qt-param" }, "SL %", slIn),
      h("label", { class: "qt-param" }, "TP %", tpIn),
      h("label", { class: "qt-param" }, "Trail %", trIn),
      h("label", { class: "qt-param" }, "Fee %", feeIn),
      h("label", { class: "qt-param" }, "Slip %", slipIn),
      h("label", { class: "qt-param" }, "Fill", intraSel),
      h(
        "button",
        {
          type: "button",
          class: "mini",
          "aria-pressed": String(customJsonOpen),
          onclick: () => {
            customJsonOpen = !customJsonOpen;
            renderTester();
          },
        },
        "JSON",
      ),
      h(
        "button",
        {
          type: "button",
          class: "mini primary",
          disabled: testerRunning,
          onclick: () => void runTester(),
        },
        testerRunning ? "Running…" : "Run on Chart",
      ),
    );

    let outNode: HTMLElement;
    if (testerError) {
      outNode = h("p", { class: "bad small" }, testerError);
    } else if (!testerResult) {
      outNode = h(
        "p",
        { class: "dim small" },
        ctx?.bars?.length
          ? `Ready on ${ctx.symbol} (${ctx.tfLabel ?? ctx.size}, ${ctx.bars.length} bars). Click Run on Chart to execute crates/qtmath Strategy Tester.`
          : "Pick a symbol & wait for bars to load, then click Run on Chart.",
      );
    } else {
      const s = testerResult.stats ?? {};
      const trades = (Array.isArray(testerResult.trades) ? testerResult.trades : []) as BacktestTrade[];
      const equity = (Array.isArray(testerResult.equity) ? testerResult.equity : []) as { time: number; value: number }[];
      const qc = testerResult.quantChecks;
      const pct = (v: unknown) => (typeof v === "number" ? `${v >= 0 ? "+" : ""}${v}%` : "—");
      const statBox = (k: string, v: string | number | null | undefined, cls = "") =>
        h("div", { class: "qt-stat" }, h("div", { class: "k" }, k), h("div", { class: `v ${cls}` }, v ?? "—"));

      const eqSeries: { pts: { x: number; y: number }[]; color: string; width?: number; dashed?: boolean }[] = [
        { pts: equity.map((e) => ({ x: Number(e.time), y: Number(e.value) })), color: "#2962ff", width: 2 },
      ];
      if (ctx?.bars?.length && equity.length) {
        const cap0 = Number(capIn.value) || 10000;
        const c0 = ctx.bars[0]?.close || 1;
        eqSeries.push({
          pts: ctx.bars
            .map((b) => ({ x: toEpochSec(b.time), y: (cap0 * b.close) / c0 }))
            .filter((p) => Number.isFinite(p.x)),
          color: "#787b86",
          width: 1.2,
          dashed: true,
        });
      }

      const qcBar = qc
        ? h(
            "div",
            { class: "qt-active-row small" },
            h(
              "div",
              {},
              h("strong", { class: qc.passed ? "up" : "warn" }, `Quant Checks: ${qc.passed ? "PASSED" : "REVIEW"}`),
              Array.isArray(qc.gates)
                ? ` · ${qc.gates.filter((g: any) => g.pass).length}/${qc.gates.length} gates passing`
                : "",
            ),
          )
        : null;

      const exportCsvBtn = h(
        "button",
        {
          type: "button",
          class: "mini",
          onclick: () => {
            const csv = tradesCsv(trades);
            const blob = new Blob([csv], { type: "text/csv" });
            const url = URL.createObjectURL(blob);
            const a = document.createElement("a");
            a.href = url;
            a.download = `${ctx?.symbol ?? "strategy"}-trades.csv`;
            a.click();
            setTimeout(() => URL.revokeObjectURL(url), 1000);
          },
        },
        "Export CSV",
      );

      const tradesRows = [...trades]
        .reverse()
        .slice(0, 300)
        .map((t) =>
          h(
            "tr",
            {},
            h("td", {}, t.side),
            h("td", {}, Number(t.entryPrice).toFixed(2)),
            h("td", {}, Number(t.exitPrice).toFixed(2)),
            h("td", { class: t.pnl >= 0 ? "up" : "down" }, `${t.pnlPct >= 0 ? "+" : ""}${Number(t.pnlPct).toFixed(2)}%`),
            h("td", {}, t.bars),
            h("td", { class: "small dim" }, t.exitReason ?? ""),
          ),
        );

      outNode = h(
        "div",
        { class: "qt-tester-out" },
        h(
          "div",
          { class: "qt-stats" },
          statBox("Net profit", pct(s.netProfitPct), (s.netProfitPct ?? 0) >= 0 ? "up" : "down"),
          statBox("Buy & hold", pct(s.buyHoldPct), (s.buyHoldPct ?? 0) >= 0 ? "up" : "down"),
          statBox("Max DD", typeof s.maxDrawdownPct === "number" ? `-${s.maxDrawdownPct}%` : "—", "down"),
          statBox("Trades", s.totalTrades),
          statBox("Win rate", typeof s.winRatePct === "number" ? `${s.winRatePct}%` : "—"),
          statBox("Profit factor", s.profitFactor),
          statBox("Sharpe", s.sharpe),
          statBox("Sortino", s.sortino),
          statBox("Avg trade", pct(s.avgTradePct)),
          statBox("Time in mkt", typeof s.exposurePct === "number" ? `${s.exposurePct}%` : "—"),
        ),
        buildLineSvg(eqSeries),
        qcBar,
        h(
          "div",
          { class: "qt-param-row" },
          h("span", { class: "small dim" }, `${trades.length} trades · ${s.feesAndSlippage ?? ""}`),
          exportCsvBtn,
        ),
        trades.length
          ? h(
              "table",
              { class: "t qt-seas-table" },
              h(
                "thead",
                {},
                h("tr", {}, h("th", {}, "Side"), h("th", {}, "Entry"), h("th", {}, "Exit"), h("th", {}, "P&L %"), h("th", {}, "Bars"), h("th", {}, "Reason")),
              ),
              h("tbody", {}, ...tradesRows),
            )
          : null,
      );
    }

    clear(bodyEl, controls, customJsonOpen ? jsonTa : null, outNode);
  }

  async function renderSeasonals() {
    cleanupTab();
    const ctx = getCtx() ?? lastSync;
    const sym = ctx?.symbol?.trim().toUpperCase();
    const yrsSel = h(
      "select",
      { "aria-label": "Seasonal years" },
      ...[3, 6, 10, 20].map((n) => h("option", { value: String(n), selected: n === seasonalYears }, String(n))),
    ) as HTMLSelectElement;
    yrsSel.addEventListener("change", () => {
      seasonalYears = Number(yrsSel.value) || 6;
      void renderSeasonals();
    });

    const noteEl = h("span", { class: "small dim" }, sym ? `Loading multi-year daily history for ${sym}…` : "Select a symbol first.");
    const contentEl = h("div", { class: "qt-seas-grid" });
    clear(
      bodyEl,
      h(
        "div",
        { class: "qt-param-row" },
        h("label", { class: "qt-param" }, "Years", yrsSel),
        h("button", { type: "button", class: "mini", onclick: () => void renderSeasonals() }, "Refresh"),
        noteEl,
      ),
      contentEl,
    );
    if (!sym) return;

    const seq = ++seasonalReqSeq;
    const srcQ = ctx?.source && ctx.source !== "ibkr" ? `&source=${encodeURIComponent(ctx.source)}` : "";
    let r = await get(`/api/market/bars?symbol=${encodeURIComponent(sym)}&size=1d&span=10Y${srcQ}`);
    if (errorOf(r) || !Array.isArray(r.data?.bars) || !r.data.bars.length) {
      r = await get(`/api/market/bars?symbol=${encodeURIComponent(sym)}&size=1d&span=5Y${srcQ}`);
    }
    if (disposed || seq !== seasonalReqSeq) return;
    const err = errorOf(r);
    const bars = (Array.isArray(r.data?.bars) ? r.data.bars : []) as OhlcBar[];
    if (err || !bars.length) {
      noteEl.textContent = err ? String(err) : "No daily history returned for seasonals.";
      return;
    }

    const res = computeSeasonals(bars);
    noteEl.textContent = `${res.years.length} calendar years · Avg of ${res.completeYears} complete years`;
    const recent = res.years.slice(-seasonalYears);
    const svgSeries: { pts: { x: number; y: number }[]; color: string; width?: number; dashed?: boolean }[] = recent.map((y, k) => ({
      pts: y.points.map((p) => ({ x: p.doy, y: p.pct })),
      color: y.year === new Date().getUTCFullYear() ? "#f0f0f0" : SEASONAL_PALETTE[k % SEASONAL_PALETTE.length],
      width: y.year === new Date().getUTCFullYear() ? 2.4 : 1.2,
    }));
    if (res.average.length) {
      svgSeries.push({
        pts: res.average.map((p) => ({ x: p.doy, y: p.pct })),
        color: "#9598a1",
        width: 1.8,
        dashed: true,
      });
    }

    const legend = h(
      "div",
      { class: "qt-param-row small" },
      ...recent.map((y, k) => {
        const col = y.year === new Date().getUTCFullYear() ? "#f0f0f0" : SEASONAL_PALETTE[k % SEASONAL_PALETTE.length];
        return h(
          "span",
          {},
          h("span", { style: `color:${col}` }, "■ "),
          `${y.year} `,
          h("strong", { class: (y.total ?? 0) >= 0 ? "up" : "down" }, y.total === null ? "—" : `${y.total >= 0 ? "+" : ""}${y.total.toFixed(1)}%`),
        );
      }),
    );

    const cell = (v: number | null) => {
      if (v === null) return h("td", { class: "dim" }, "·");
      const alpha = Math.min(1, Math.abs(v) / 15);
      const bg = v >= 0 ? `rgba(8,153,129,${(0.12 + alpha * 0.5).toFixed(2)})` : `rgba(242,54,69,${(0.12 + alpha * 0.5).toFixed(2)})`;
      return h("td", { style: `background:${bg}` }, `${v >= 0 ? "+" : ""}${v.toFixed(1)}`);
    };

    const table = h(
      "table",
      { class: "t qt-seas-table" },
      h("thead", {}, h("tr", {}, h("th", {}, "Year"), ...MONTHS.map((m) => h("th", {}, m)), h("th", {}, "YTD"))),
      h(
        "tbody",
        {},
        ...[...res.monthly]
          .reverse()
          .slice(0, seasonalYears)
          .map((row) => h("tr", {}, h("td", {}, h("strong", {}, row.year)), ...row.months.map(cell), cell(row.total))),
        h("tr", {}, h("td", {}, h("strong", {}, "Avg")), ...res.monthAvg.map((m) => cell(m?.avg ?? null)), h("td", {})),
        h("tr", {}, h("td", {}, "% Up"), ...res.monthAvg.map((m) => h("td", {}, m ? `${Math.round(m.upPct)}%` : "·")), h("td", {})),
      ),
    );

    clear(contentEl, h("div", {}, buildLineSvg(svgSeries, 150), legend), table);
  }

  function renderStops() {
    cleanupTab();
    const stopCleanup = renderQuasiStopsTab(bodyEl, {
      getSymbol: () => getCtx()?.symbol ?? lastSync?.symbol ?? "",
      getLastPrice: () => {
        if (lastTickPx !== null) return lastTickPx;
        const bars = (getCtx() ?? lastSync)?.bars;
        return bars?.length ? bars[bars.length - 1].close : null;
      },
    });
    stopTabCleanup = stopCleanup;
  }

  function renderAlerts() {
    cleanupTab();
    stopTabCleanup = renderAlertsTab(bodyEl, {
      getSymbol: () => getCtx()?.symbol ?? lastSync?.symbol ?? "",
      getTf: () => getCtx()?.tfLabel ?? lastSync?.tfLabel ?? getCtx()?.size ?? lastSync?.size ?? "1D",
      getLastPrice: () => {
        if (lastTickPx !== null) return lastTickPx;
        const bars = (getCtx() ?? lastSync)?.bars;
        return bars?.length ? bars[bars.length - 1].close : 0;
      },
    });
  }

  function renderEditor() {
    cleanupTab();
    stopTabCleanup = renderIndicatorEditorTab(bodyEl, {
      onAddToChart: (def) => opts.onAddCustomInd?.(def),
    });
  }

  function paintActiveTab() {
    paintHeader();
    if (dockEl.hidden) return;
    if (activeTab === "tester") renderTester();
    else if (activeTab === "seasonals") void renderSeasonals();
    else if (activeTab === "stops") renderStops();
    else if (activeTab === "alerts") renderAlerts();
    else renderEditor();
  }

  const makeTab = (id: DockTab, label: string) => {
    const b = h(
      "button",
      {
        type: "button",
        class: "mini",
        "aria-pressed": String(activeTab === id),
        onclick: () => {
          activeTab = id;
          paintActiveTab();
        },
      },
      label,
    ) as HTMLButtonElement;
    tabBtns.set(id, b);
    return b;
  };

  dockEl.append(
    h(
      "div",
      { class: "qt-dock-head" },
      titleEl,
      h(
        "div",
        { class: "seg qt-dock-tabs" },
        makeTab("tester", "TESTER"),
        makeTab("seasonals", "SEASONALS"),
        makeTab("stops", "STOPS (24H)"),
        makeTab("alerts", "ALERTS"),
        makeTab("editor", "EDITOR"),
      ),
      h(
        "button",
        {
          type: "button",
          class: "mini",
          "aria-label": "Close dock",
          onclick: () => {
            dockEl.hidden = true;
            dockBtn.setAttribute("aria-pressed", "false");
            cleanupTab();
          },
        },
        "×",
      ),
    ),
    bodyEl,
  );

  dockBtn.addEventListener("click", () => {
    dockEl.hidden = !dockEl.hidden;
    dockBtn.setAttribute("aria-pressed", String(!dockEl.hidden));
    if (dockEl.hidden) cleanupTab();
    else paintActiveTab();
  });

  function onSync(args: QtDockSyncCtx) {
    lastSync = args;
    paintHeader();
    if (!dockEl.hidden && activeTab === "seasonals") void renderSeasonals();
    else if (!dockEl.hidden && activeTab === "stops") renderStops();
  }

  function onTick(last: number) {
    if (Number.isFinite(last) && last > 0) lastTickPx = last;
  }

  function openTab(tab: DockTab) {
    activeTab = tab;
    dockEl.hidden = false;
    dockBtn.setAttribute("aria-pressed", "true");
    paintActiveTab();
  }

  function dispose() {
    disposed = true;
    testerReqSeq++;
    seasonalReqSeq++;
    cleanupTab();
    dockEl.remove();
  }

  return { dockBtn, dockEl, onSync, onTick, openTab, dispose };
}
