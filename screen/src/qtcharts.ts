import { HistogramSeries, LineSeries, type IChartApi, type ISeriesApi, type SeriesType, type Time } from "lightweight-charts";
import { errorOf, get, post } from "./api";
import { clear, h } from "./ui";
import { resampleBars, toEpochSec, type OhlcBar } from "./qtseries";
import { createQtDock } from "./qtdock";
import { evaluateAlertRules, notifyAlertTriggered, openCreateAlertModal } from "./qtalerts";
import { evaluateCustomIndicator, loadCustomIndicators, type CustomIndicatorDef } from "./qtcustom";
import { QT_CATALOG } from "./qtcatalog";
import { SUB_MAX_SHARE, SUB_MIN_SHARE, balanceChartPanes, pruneEmptyTrailingPanes } from "./chartpanes";
import { QUASI_EVENT, evaluateQuasiRules, showQuasiAlertBanner, syncQuasiPriceLines } from "./quasistops";

export interface BuiltinIndAdapter {
  items: readonly [string, string][];
  isOn: (key: string) => boolean;
  toggle: (key: string) => void;
  keywords?: Partial<Record<string, string>>;
  categories?: Partial<Record<string, string>>;
  /** Candles as wide as their volume: a chart type, found here by a search. */
  wide?: { name: string; isOn: () => boolean; toggle: () => void };
  volumeMode?: () => "separate_pane" | "overlaid" | "off";
  toggleVolumeMode?: () => void;
}

export interface QtIndInput {
  key: string;
  label?: string;
  type: string;
  default?: unknown;
  options?: string[];
}

export interface QtIndMeta {
  id: string;
  name?: string;
  category?: string;
  overlay?: boolean;
  inputs: QtIndInput[];
  outputs: string[];
}

export interface QtIndInstance {
  uid: string;
  id: string;
  name: string;
  overlay: boolean;
  params: Record<string, unknown>;
  hidden?: boolean;
}

const INDS_STORAGE_KEY = "jz.chart.qtinds.v1";
const COMPARE_STORAGE_KEY = "jz.chart.compare.v1";
const CLEAR = "rgba(0, 0, 0, 0)";

/** A line's name on the chart, in plain words. */
export function lineName(inst: { id: string; params?: Record<string, unknown> }, out: string): string {
  if (inst.id === "pdhl") return `Prev ${String(inst.params?.period ?? "day")} ${out}`;
  if (inst.id === "pivots") return out === "p" ? "Pivot" : out.toUpperCase();
  return `${inst.id}:${out}`;
}

/** An indicator's line. Where a new day, week or month starts, the piece that would join it to the last one is not drawn. */
export function linePoints(times: Time[], vals: unknown[], breaks: unknown[]) {
  const pts: { time: Time; value: number; color?: string }[] = [];
  for (let j = 0; j < Math.min(times.length, vals.length); j++) {
    const value = vals[j];
    if (typeof value !== "number" || !Number.isFinite(value)) continue;
    pts.push(breaks[j + 1] === true && j + 1 < times.length ? { time: times[j], value, color: CLEAR } : { time: times[j], value });
  }
  return pts;
}

const PALETTE = ["#2962ff", "#ff9800", "#089981", "#f23645", "#ab47bc", "#26c6da", "#ffd54f", "#ec407a"];

export async function fetchQtCatalog(): Promise<QtIndMeta[]> {
  return [...QT_CATALOG];
}

function loadJson<T>(key: string, fallback: T): T {
  try {
    const raw = localStorage.getItem(key);
    return raw ? (JSON.parse(raw) as T) : fallback;
  } catch {
    return fallback;
  }
}

function saveJson(key: string, val: unknown) {
  try {
    localStorage.setItem(key, JSON.stringify(val));
  } catch {
  }
}

export class VolumeProfilePrimitive {
  private barsFn: () => readonly OhlcBar[];
  private chartFn: () => IChartApi | null;
  private rows: number;
  private widthPct: number;
  private valueAreaPct: number;
  private series: any = null;
  private _view: any;

  constructor(chartFn: () => IChartApi | null, barsFn: () => readonly OhlcBar[], params: Record<string, unknown> = {}) {
    this.chartFn = chartFn;
    this.barsFn = barsFn;
    this.rows = Math.max(4, Math.min(200, Number(params.rows ?? 24) || 24));
    this.widthPct = Math.max(5, Math.min(80, Number(params.width ?? 30) || 30));
    this.valueAreaPct = Math.max(10, Math.min(100, Number(params.valueArea ?? 70) || 70));
    this._view = {
      zOrder: () => "bottom",
      renderer: () => ({
        draw: (target: any) =>
          target.useMediaCoordinateSpace(({ context, mediaSize }: { context: CanvasRenderingContext2D; mediaSize: { width: number; height: number } }) =>
            this.draw(context, mediaSize),
          ),
      }),
    };
  }

  attached({ series }: { series: any }) {
    this.series = series;
  }

  detached() {
    this.series = null;
  }

  updateAllViews() {}

  paneViews() {
    return [this._view];
  }

  static profile(bars: readonly OhlcBar[], rows: number, valueAreaPct: number) {
    let hi = -Infinity;
    let lo = Infinity;
    for (const b of bars) {
      if (b.high > hi) hi = b.high;
      if (b.low < lo) lo = b.low;
    }
    if (!Number.isFinite(hi) || hi <= lo) return null;
    const step = (hi - lo) / rows;
    const up = new Array<number>(rows).fill(0);
    const down = new Array<number>(rows).fill(0);
    for (const b of bars) {
      const v = b.volume ?? 0;
      if (!(v > 0)) continue;
      const a = Math.max(0, Math.min(rows - 1, Math.floor((b.low - lo) / step)));
      const z = Math.max(0, Math.min(rows - 1, Math.floor((b.high - lo) / step)));
      const share = v / (z - a + 1);
      for (let k = a; k <= z; k++) (b.close >= b.open ? up : down)[k] += share;
    }
    const total = up.map((u, k) => u + down[k]);
    const sum = total.reduce((s, x) => s + x, 0);
    if (!(sum > 0)) return null;
    let poc = 0;
    for (let k = 1; k < total.length; k++) if (total[k] > total[poc]) poc = k;
    let inside = total[poc];
    let a = poc;
    let z = poc;
    while (inside < (sum * valueAreaPct) / 100 && (a > 0 || z < rows - 1)) {
      const below = a > 0 ? total[a - 1] : -1;
      const above = z < rows - 1 ? total[z + 1] : -1;
      if (above >= below) inside += total[++z];
      else inside += total[--a];
    }
    return { lo, step, up, down, total, poc, vaLow: a, vaHigh: z, max: Math.max(...total) };
  }

  private draw(ctx: CanvasRenderingContext2D, size: { width: number; height: number }) {
    const chart = this.chartFn();
    const bars = this.barsFn();
    if (!chart || !bars.length || !this.series?.priceToCoordinate) return;
    const range = chart.timeScale().getVisibleLogicalRange();
    if (!range) return;
    const from = Math.max(0, Math.floor(range.from));
    const to = Math.min(bars.length - 1, Math.ceil(range.to));
    if (to <= from) return;
    const prof = VolumeProfilePrimitive.profile(bars.slice(from, to + 1), this.rows, this.valueAreaPct);
    if (!prof || !(prof.max > 0)) return;
    const W = (size.width * this.widthPct) / 100;
    const x0 = size.width - W;
    for (let k = 0; k < prof.total.length; k++) {
      const yTop = this.series.priceToCoordinate(prof.lo + (k + 1) * prof.step);
      const yBot = this.series.priceToCoordinate(prof.lo + k * prof.step);
      if (yTop == null || yBot == null) continue;
      const barH = Math.max(1, yBot - yTop - 1);
      const inVa = k >= prof.vaLow && k <= prof.vaHigh;
      const uw = (prof.up[k] / prof.max) * W;
      const dw = (prof.down[k] / prof.max) * W;
      ctx.fillStyle = inVa ? "rgba(8,153,129,0.45)" : "rgba(8,153,129,0.2)";
      ctx.fillRect(x0 + W - uw - dw, yTop, uw, barH);
      ctx.fillStyle = inVa ? "rgba(242,54,69,0.45)" : "rgba(242,54,69,0.2)";
      ctx.fillRect(x0 + W - dw, yTop, dw, barH);
    }
    const yPoc = this.series.priceToCoordinate(prof.lo + (prof.poc + 0.5) * prof.step);
    if (yPoc != null) {
      ctx.strokeStyle = "#ff9800";
      ctx.lineWidth = 1;
      ctx.setLineDash([4, 3]);
      ctx.beginPath();
      ctx.moveTo(0, yPoc);
      ctx.lineTo(size.width, yPoc);
      ctx.stroke();
      ctx.setLineDash([]);
      ctx.fillStyle = "#ff9800";
      ctx.font = "10px IBM Plex Mono, monospace";
      ctx.textAlign = "right";
      ctx.fillText("POC", size.width - 4, yPoc - 4);
    }
  }
}

function defaultsOf(meta: QtIndMeta): Record<string, unknown> {
  const out: Record<string, unknown> = {};
  for (const inp of meta.inputs ?? []) {
    if (inp.default !== undefined) out[inp.key] = inp.default;
  }
  return out;
}

export interface QtChartSyncArgs {
  chart: IChartApi;
  main: ISeriesApi<SeriesType>;
  bars: readonly OhlcBar[];
  /** Candles before the ones drawn: indicators and alerts are worked out from both. */
  lead?: readonly OhlcBar[];
  /** Where the day shown starts among `bars`, when the days before it are drawn too. */
  day?: number;
  source: string;
  range: string;
  size: string;
  tfLabel?: string;
  ext: boolean;
  symbol: string;
  span: string;
  inPlace?: boolean;
  paneHeights?: readonly number[];
  paneRatios?: readonly number[];
}

const withLead = (a: QtChartSyncArgs) => (a.lead?.length ? [...a.lead, ...a.bars] : a.bars);
/** Where the day starts among all of them: a VWAP starts again there. */
const dayOf = (a: QtChartSyncArgs) => a.lead?.length || a.day || 0;

export function createQtChartAddon(onChange: () => void, builtins?: BuiltinIndAdapter, onListChange?: () => void) {
  let activeInds: QtIndInstance[] = loadJson<QtIndInstance[]>(INDS_STORAGE_KEY, []);
  if (!Array.isArray(activeInds)) activeInds = [];
  let compareSyms: string[] = loadJson<string[]>(COMPARE_STORAGE_KEY, []);
  if (!Array.isArray(compareSyms)) compareSyms = [];

  let addedSeries: ISeriesApi<SeriesType>[] = [];
  let attachedPrims: { series: any; prim: any }[] = [];
  let lastChartRef: IChartApi | null = null;
  let lastLayoutSig = "";
  let seriesMap = new Map<string, { series: ISeriesApi<SeriesType>; pane: number; uid?: string }>();
  let qtPaneRatios = new Map<string, number>();
  const ownedQtPanes = new Set<number>();
  let detachQuasiLines: (() => void) | null = null;
  let syncSeq = 0;
  let lastArgs: QtChartSyncArgs | null = null;
  let openDlg: HTMLElement | null = null;
  let disposed = false;

  const indBtn = h(
    "button",
    {
      type: "button",
      class: "mini cmenu-btn",
      "aria-haspopup": "dialog",
      "aria-expanded": "false",
      title: "Indicators: quick built-ins, 89 Quant indicators, and custom indicators",
    },
  ) as HTMLButtonElement;
  const cmpBtn = h("button", { type: "button", class: "mini cv-qt-cmp", title: "Compare symbols on chart" }) as HTMLButtonElement;
  /** What is not as usual, said on the button. */
  let odd = "";

  const paintBadges = () => {
    clear(indBtn, ["Indicators", activeInds.length || ""].filter(Boolean).join(" · "), odd ? h("span", { class: "cv-odd" }, ` · ${odd}`) : null, " ▾");
    cmpBtn.textContent = ["Compare", ...compareSyms].join(" ");
  };

  const saveInds = () => {
    saveJson(INDS_STORAGE_KEY, activeInds);
    paintBadges();
    onListChange?.();
    onChange();
  };

  const addCustomIndToChart = (def: CustomIndicatorDef) => {
    activeInds.push({
      uid: `custom-${Date.now()}-${Math.random().toString(36).slice(2, 6)}`,
      id: def.id,
      name: def.name,
      overlay: def.overlay,
      params: {},
    });
    saveInds();
  };

  const dock = createQtDock(() => lastArgs, { onAddCustomInd: addCustomIndToChart });

  paintBadges();

  const saveCompare = () => {
    saveJson(COMPARE_STORAGE_KEY, compareSyms);
    paintBadges();
    onListChange?.();
    onChange();
  };

  function closeModal() {
    if (openDlg) {
      openDlg.remove();
      openDlg = null;
    }
  }

  function captureQtPaneRatios(chart?: IChartApi | null) {
    if (!chart || typeof (chart as any).panes !== "function") return;
    const panes = (chart as any).panes() as { getHeight?: () => number }[];
    if (!Array.isArray(panes) || panes.length <= 1) return;
    const heights = panes.map((p) => p?.getHeight?.());
    if (heights.some((h) => typeof h !== "number" || !Number.isFinite(h) || h < 0)) return;
    const total = (heights as number[]).reduce((a, b) => a + b, 0);
    if (!Number.isFinite(total) || total < 120) return;
    if ((heights[0] as number) / total < 0.45) return;
    for (const entry of seriesMap.values()) {
      if (entry.uid && entry.pane > 0) {
        const hPx = heights[entry.pane] as number | undefined;
        if (typeof hPx === "number" && Number.isFinite(hPx) && hPx > 0) {
          qtPaneRatios.set(entry.uid, Math.min(SUB_MAX_SHARE, Math.max(SUB_MIN_SHARE, hPx / total)));
        }
      }
    }
  }

  function clearSeries(chart?: IChartApi | null) {
    captureQtPaneRatios(chart);
    detachQuasiLines?.();
    detachQuasiLines = null;
    for (const p of attachedPrims) {
      try {
        p.series?.detachPrimitive?.(p.prim);
      } catch {
      }
    }
    attachedPrims = [];
    if (chart) {
      for (const s of addedSeries) {
        try {
          chart.removeSeries(s);
        } catch {
        }
      }
    }
    addedSeries = [];
    const prevOwned = new Set<number>(ownedQtPanes);
    ownedQtPanes.clear();
    seriesMap.clear();
    lastLayoutSig = "";
    pruneEmptyTrailingPanes(chart as any, { candidateEmptyIndices: prevOwned });
  }

  const listWrap = h("div", { class: "qt-dlg-list" });
  const activeWrap = h("div", { class: "qt-dlg-active" });
  const searchIn = h("input", {
    type: "search",
    placeholder: "Search indicators…",
    "aria-label": "Search indicators",
  }) as HTMLInputElement;
  let catFilter = "all";

  const closeStudio = () => {
    const inside = !studioPanel.hidden && studioPanel.contains(document.activeElement);
    studioPanel.hidden = true;
    if (studioPanel.parentElement !== indMenu.el) indMenu.el.append(studioPanel);
    if (inside) indBtn.focus();
    indBtn.setAttribute("aria-expanded", "false");
  };

  const SOURCE_OPTIONS = ["close", "open", "high", "low", "hl2", "hlc3", "ohlc4"];

  const paintActive = () => {
    if (!activeInds.length) {
      activeWrap.hidden = true;
      clear(activeWrap);
      return;
    }
    activeWrap.hidden = false;
    clear(
      activeWrap,
      h("div", { class: "label" }, `ACTIVE QUANT / CUSTOM (${activeInds.length})`),
      ...activeInds.map((inst) => {
        const meta = QT_CATALOG.find((m) => m.id === inst.id);
        const paramInputs = (meta?.inputs ?? []).map((inp) => {
          const val = inst.params[inp.key] ?? inp.default ?? "";
          if (inp.type === "source") {
            const sel = h(
              "select",
              {
                class: "mini",
                "aria-label": inp.label ?? inp.key,
                onchange: () => {
                  inst.params[inp.key] = sel.value;
                  saveInds();
                },
              },
              ...SOURCE_OPTIONS.map((opt) => h("option", { value: opt, selected: String(val || "close") === opt ? "selected" : null }, opt)),
            ) as HTMLSelectElement;
            return h("label", { class: "qt-param" }, inp.label ?? inp.key, sel);
          }
          if (inp.type === "select" && Array.isArray(inp.options)) {
            const sel = h(
              "select",
              {
                class: "mini",
                "aria-label": inp.label ?? inp.key,
                onchange: () => {
                  inst.params[inp.key] = sel.value;
                  saveInds();
                },
              },
              ...inp.options.map((opt) => h("option", { value: opt, selected: String(val) === opt ? "selected" : null }, opt)),
            ) as HTMLSelectElement;
            return h("label", { class: "qt-param" }, inp.label ?? inp.key, sel);
          }
          const field = h("input", {
            type: inp.type === "int" || inp.type === "float" ? "number" : "text",
            step: inp.type === "float" ? "any" : inp.type === "int" ? "1" : undefined,
            value: String(val),
            "aria-label": inp.label ?? inp.key,
            onchange: () => {
              inst.params[inp.key] = inp.type === "int" || inp.type === "float" ? Number(field.value) : field.value;
              saveInds();
            },
          }) as HTMLInputElement;
          return h("label", { class: "qt-param" }, inp.label ?? inp.key, field);
        });
        const toggleHide = h(
          "button",
          {
            type: "button",
            class: "mini",
            onclick: () => {
              inst.hidden = !inst.hidden;
              paintActive();
              saveInds();
            },
          },
          inst.hidden ? "Show" : "Hide",
        );
        const remBtn = h(
          "button",
          {
            type: "button",
            class: "mini",
            onclick: () => {
              activeInds = activeInds.filter((x) => x.uid !== inst.uid);
              paintActive();
              saveInds();
            },
          },
          "Remove",
        );
        return h(
          "div",
          { class: "qt-active-row" },
          h("div", { class: "qt-active-head" }, h("span", {}, inst.name), h("span", { class: "qt-active-acts" }, toggleHide, remBtn)),
          paramInputs.length ? h("div", { class: "qt-param-row" }, ...paramInputs) : null,
        );
      }),
    );
  };

  const CAT_LABELS: Record<string, string> = {
    all: "ALL",
    builtin: "BUILT-IN",
    quant: "QUANT",
    custom: "CUSTOM",
    averages: "AVERAGES",
    volume: "VOLUME",
    bands: "BANDS",
    momentum: "MOMENTUM",
    trend: "TREND",
    profiles: "PROFILES",
    patterns: "PATTERNS",
  };
  const cats = [
    "all",
    ...(builtins ? ["builtin"] : []),
    "quant",
    "custom",
    ...new Set(QT_CATALOG.map((c) => c.category ?? "other")),
  ];
  const catButtons = new Map<string, HTMLButtonElement>();
  const catBar = h(
    "div",
    { class: "seg qt-cat-bar" },
    ...cats.map((cat) => {
      const b = h(
        "button",
        {
          type: "button",
          class: "mini",
          "aria-pressed": String(cat === catFilter),
          onclick: () => {
            catFilter = cat;
            for (const [k, btn] of catButtons) btn.setAttribute("aria-pressed", String(k === cat));
            paintCatalog();
          },
        },
        CAT_LABELS[cat] ?? cat.toUpperCase(),
      ) as HTMLButtonElement;
      catButtons.set(cat, b);
      return b;
    }),
  );

  const GROUP_LABELS: [string, string][] = [
    ["quant", "QUANT (BONUS)"],
    ["custom", "CUSTOM INDICATORS"],
    ["averages", "MOVING AVERAGES"],
    ["volume", "VOLUME"],
    ["bands", "BANDS & VOLATILITY"],
    ["momentum", "MOMENTUM"],
    ["trend", "TREND"],
    ["profiles", "VOLUME PROFILES"],
    ["patterns", "PATTERNS"],
  ];

  const addBuiltin = (m: QtIndMeta) => {
    activeInds.push({
      uid: `${m.id}-${Date.now()}-${Math.random().toString(36).slice(2, 6)}`,
      id: m.id,
      name: m.name ?? m.id,
      overlay: m.overlay !== false,
      params: defaultsOf(m),
    });
    paintActive();
    saveInds();
  };

  const makeClickableRow = (content: HTMLElement[], onPick: () => void) =>
    h(
      "div",
      {
        class: "qt-cat-row clickable",
        role: "button",
        tabindex: "0",
        onclick: onPick,
        onkeydown: (e: Event) => {
          const ke = e as KeyboardEvent;
          if (ke.key === "Enter" || ke.key === " ") {
            ke.preventDefault();
            onPick();
          }
        },
      },
      ...content,
    );

  const paintCatalog = () => {
    const q = searchIn.value.trim().toLowerCase();
    const customNow = loadCustomIndicators();
    const total = (builtins?.items.length ?? 0) + QT_CATALOG.length + customNow.length;
    searchIn.placeholder = `Search ${total} indicators…`;
    const sections: HTMLElement[] = [];

    const builtinCats = builtins?.categories ? Object.values(builtins.categories) : [];
    if (builtins && (catFilter === "all" || catFilter === "builtin" || builtinCats.includes(catFilter))) {
      const builtinRows: HTMLElement[] = [];
      for (const [k, name] of builtins.items) {
        if (catFilter !== "all" && catFilter !== "builtin" && builtins.categories?.[k] !== catFilter) continue;
        const kw = (builtins.keywords?.[k] ?? "").toLowerCase();
        if (q && !k.toLowerCase().includes(q) && !name.toLowerCase().includes(q) && !kw.includes(q)) continue;
        const ownPane = k === "volume" || k === "rvol" || k === "rsi" || k === "macd";
        const placeSpan = h("span", { class: "qt-cat-place" }, ownPane ? "own pane · instant" : "on price · instant");
        let volModeBtn: HTMLButtonElement | null = null;
        if (k === "volume" && builtins.volumeMode && builtins.toggleVolumeMode) {
          const paintVolBtn = () => {
            const overlaid = builtins.volumeMode!() === "overlaid";
            volModeBtn!.textContent = overlaid ? "Overlay (behind)" : "Separate pane";
            volModeBtn!.setAttribute("aria-pressed", String(overlaid));
            placeSpan.textContent = overlaid ? "behind candles · Vol + RVOL" : "own pane · Vol + RVOL";
          };
          volModeBtn = h(
            "button",
            {
              type: "button",
              class: "mini qt-vol-mode",
              title: "Switch Volume between overlaid behind candles and separate lower pane",
              onclick: () => {
                builtins.toggleVolumeMode!();
                paintVolBtn();
                for (const b of listWrap.querySelectorAll<HTMLButtonElement>("button[data-k]")) {
                  b.setAttribute("aria-checked", String(builtins.isOn(b.getAttribute("data-k") ?? "")));
                }
              },
            },
            "",
          ) as HTMLButtonElement;
          paintVolBtn();
        }
        builtinRows.push(
          h(
            "div",
            { class: "qt-cat-row qt-builtin-row" },
            h(
              "button",
              {
                type: "button",
                class: "qt-ind-pick",
                role: "menuitemcheckbox",
                "aria-checked": String(builtins.isOn(k)),
                "data-k": k,
                onclick: () => {
                  builtins.toggle(k);
                  for (const b of listWrap.querySelectorAll<HTMLButtonElement>("button[data-k]")) {
                    b.setAttribute("aria-checked", String(builtins.isOn(b.getAttribute("data-k") ?? "")));
                  }
                },
              },
              name,
            ),
            volModeBtn,
            placeSpan,
          ),
        );
      }
      const wide = builtins.wide;
      if (wide && q && (catFilter === "all" || catFilter === "builtin") && "volume candles wide width".includes(q)) {
        const pick = h("button", { type: "button", class: "qt-ind-pick", role: "menuitemcheckbox", "aria-checked": String(wide.isOn()) }, wide.name);
        pick.addEventListener("click", () => {
          wide.toggle();
          pick.setAttribute("aria-checked", String(wide.isOn()));
        });
        builtinRows.unshift(h("div", { class: "qt-cat-row qt-builtin-row" }, pick, h("span", { class: "qt-cat-place" }, "chart type")));
      }
      if (builtinRows.length) {
        sections.push(h("div", { class: "qt-cat-head" }, "QUICK / BUILT-IN (INSTANT)"), ...builtinRows);
      }
    }

    const byGroup = new Map<string, HTMLElement[]>();
    const pushRow = (grp: string, row: HTMLElement) => {
      const arr = byGroup.get(grp);
      if (arr) arr.push(row);
      else byGroup.set(grp, [row]);
    };

    for (const cd of customNow) {
      if (catFilter !== "all" && catFilter !== "custom") continue;
      if (q && !cd.id.toLowerCase().includes(q) && !cd.name.toLowerCase().includes(q)) continue;
      pushRow(
        "custom",
        makeClickableRow(
          [h("span", {}, h("strong", {}, cd.name)), h("span", { class: "qt-cat-place" }, cd.overlay ? "on price" : "own pane")],
          () => {
            addCustomIndToChart(cd);
            paintActive();
          },
        ),
      );
    }

    for (const m of QT_CATALOG) {
      const grp = m.id === "markov" ? "quant" : (m.category ?? "other");
      if (catFilter !== "all" && catFilter !== grp && !(catFilter === (m.category ?? "other"))) continue;
      if (q && !m.id.toLowerCase().includes(q) && !(m.name ?? "").toLowerCase().includes(q)) continue;
      pushRow(
        grp,
        makeClickableRow(
          [h("span", {}, m.name ?? m.id), h("span", { class: "qt-cat-place" }, m.overlay ? "on price" : "own pane")],
          () => addBuiltin(m),
        ),
      );
    }

    for (const [key, title] of GROUP_LABELS) {
      const rows = byGroup.get(key);
      if (rows?.length) {
        sections.push(h("div", { class: "qt-cat-head" }, title), ...rows);
      }
    }
    for (const [key, rows] of byGroup) {
      if (!GROUP_LABELS.some(([k]) => k === key) && rows.length) {
        sections.push(h("div", { class: "qt-cat-head" }, key.toUpperCase()), ...rows);
      }
    }

    if (!sections.length) return clear(listWrap, h("p", { class: "dim small" }, "No matching indicator."));
    clear(listWrap, ...sections);
  };

  searchIn.addEventListener("input", paintCatalog);

  const footer = h(
    "div",
    { class: "qt-modal-foot" },
    h("span", { class: "small dim" }, "No limit per chart. Write your own in the Indicator editor tab."),
    h(
      "button",
      {
        type: "button",
        class: "mini",
        onclick: () => {
          closeStudio();
          dock.openTab("editor");
        },
      },
      "New custom indicator",
    ),
  );
  const studioCard = h(
    "div",
    { class: "qt-modal-card" },
    h("div", { class: "qt-modal-head" }, h("strong", {}, "Indicators"), h("button", { type: "button", class: "mini", onclick: closeStudio }, "Done")),
    activeWrap,
    h("div", { class: "qt-modal-filter" }, searchIn),
    catBar,
    listWrap,
    footer,
  );
  const studioPanel = h(
    "div",
    { class: "cmenu-list qt-ind-studio", role: "dialog", "aria-modal": "true", "aria-label": "Indicators", hidden: true },
    studioCard,
  );
  studioCard.addEventListener("click", (e) => e.stopPropagation());
  studioPanel.addEventListener("click", (e) => {
    if (e.target === studioPanel) closeStudio();
  });

  paintActive();
  paintCatalog();

  indBtn.addEventListener("click", () => {
    const open = studioPanel.hidden;
    for (const l of document.querySelectorAll(".cmenu-list")) (l as HTMLElement).hidden = true;
    if (open) {
      paintActive();
      paintCatalog();
      // Over the whole page: a chart's column that scrolls would cut it off.
      document.body.append(studioPanel);
      studioPanel.hidden = false;
      indBtn.setAttribute("aria-expanded", "true");
      searchIn.focus();
    } else {
      closeStudio();
    }
  });

  const onEsc = (e: KeyboardEvent) => {
    if (e.key === "Escape" && !studioPanel.hidden) closeStudio();
  };
  if (typeof document !== "undefined") document.addEventListener("keydown", onEsc);

  const indMenu = {
    el: h("div", { class: "cmenu" }, indBtn, studioPanel),
    btn: indBtn,
    close: closeStudio,
    say: (word: string) => {
      if (odd === word) return;
      odd = word;
      paintBadges();
    },
  };

  function openCompareModal() {
    closeModal();
    const symIn = h("input", { type: "text", placeholder: "Add symbol (e.g. SPY, QQQ)", "aria-label": "Compare symbol" }) as HTMLInputElement;
    const listEl = h("div", { class: "qt-dlg-active" });
    const paintList = () => {
      if (!compareSyms.length) return clear(listEl, h("p", { class: "dim small" }, "No comparison symbols added."));
      clear(
        listEl,
        ...compareSyms.map((s) =>
          h(
            "div",
            { class: "qt-cat-row" },
            h("strong", {}, s),
            h(
              "button",
              {
                type: "button",
                class: "mini",
                onclick: () => {
                  compareSyms = compareSyms.filter((x) => x !== s);
                  paintList();
                  saveCompare();
                },
              },
              "Remove",
            ),
          ),
        ),
      );
    };
    const addForm = h(
      "form",
      {
        class: "qt-modal-filter",
        onsubmit: (e: Event) => {
          e.preventDefault();
          const sym = symIn.value.trim().toUpperCase();
          if (sym && !compareSyms.includes(sym)) {
            compareSyms.push(sym);
            symIn.value = "";
            paintList();
            saveCompare();
          }
        },
      },
      symIn,
      h("button", { type: "submit", class: "mini primary" }, "Add"),
    );
    const box = h(
      "div",
      { class: "qt-modal-card", role: "dialog", "aria-modal": "true", "aria-label": "Compare symbols" },
      h("div", { class: "qt-modal-head" }, h("strong", {}, "Compare Symbols (% Change)"), h("button", { type: "button", class: "mini", onclick: closeModal }, "Done")),
      addForm,
      listEl,
    );
    const backdrop = h("div", { class: "qt-modal-back" }, box);
    backdrop.addEventListener("click", (e) => {
      if (e.target === backdrop) closeModal();
    });
    document.body.append(backdrop);
    openDlg = backdrop;
    paintList();
    symIn.focus();
  }

  cmpBtn.addEventListener("click", () => openCompareModal());

  let suppressQuasiLines = false;
  const drawQuasiLines = (main: any, symbol: string) => {
    detachQuasiLines?.();
    detachQuasiLines = suppressQuasiLines ? null : syncQuasiPriceLines(main, symbol);
  };
  const onQuasiChanged = () => {
    if (disposed || !lastArgs) return;
    drawQuasiLines(lastArgs.main, lastArgs.symbol);
  };
  if (typeof window !== "undefined") window.addEventListener(QUASI_EVENT, onQuasiChanged);

  async function sync(args: QtChartSyncArgs) {
    lastArgs = args;
    const seq = ++syncSeq;
    if (lastChartRef !== args.chart) {
      addedSeries = [];
      attachedPrims = [];
      seriesMap.clear();
      lastLayoutSig = "";
    }
    dock.onSync(args);
    drawQuasiLines(args.main, args.symbol);
    const early = args.lead?.length ?? 0;
    const calcBars = withLead(args);
    if (args.symbol && args.bars.length) {
      const lastClose = args.bars[args.bars.length - 1].close;
      for (const al of evaluateAlertRules(args.symbol, calcBars, undefined, dayOf(args), args.tfLabel ?? args.size)) {
        notifyAlertTriggered(al, lastClose);
      }
    }

    const visibleInds = activeInds.filter((x) => !x.hidden);
    const activeCmpSyms = compareSyms.filter((sym) => sym !== args.symbol);
    if (disposed || (!visibleInds.length && !activeCmpSyms.length) || !args.bars.length) {
      if (args.inPlace && seriesMap.size === 0 && attachedPrims.length === 0 && ownedQtPanes.size === 0) {
        lastChartRef = args.chart;
        return;
      }
      clearSeries(args.chart);
      if (args.bars.length && !args.inPlace) {
        balanceChartPanes(args.chart as any, { savedRatios: args.paneRatios, fallbackHeightsPx: args.paneHeights });
      }
      lastChartRef = args.chart;
      return;
    }

    const times = args.bars.map((b) => b.time as Time);
    const reqBars = calcBars.map((b) => ({
      time: typeof b.time === "number" ? b.time : toEpochSec(b.time),
      open: b.open,
      high: b.high,
      low: b.low,
      close: b.close,
      volume: b.volume ?? 0,
    }));

    const customInds = visibleInds.filter((x) => x.id.startsWith("custom:"));
    const srvInds = visibleInds.filter((x) => !x.id.startsWith("custom:"));
    const customDefs = loadCustomIndicators();

    interface SeriesPlan {
      key: string;
      uid: string;
      overlay: boolean;
      isHist: boolean;
      color: string;
      lineWidth?: number;
      priceScaleId?: string;
      title: string;
      pts: any[];
    }
    const seriesPlans: SeriesPlan[] = [];
    const primPlans: QtIndInstance[] = [];

    for (let ci = 0; ci < customInds.length; ci++) {
      const inst = customInds[ci];
      const def = customDefs.find((d) => d.id === inst.id);
      if (!def) continue;
      const { outputs } = evaluateCustomIndicator(def, calcBars, dayOf(args));
      let oi = 0;
      for (const [outKey, arr] of Object.entries(outputs)) {
        const pts: any[] = [];
        for (let j = 0; j < Math.min(times.length, arr.length - early); j++) {
          const val = arr[early + j];
          if (typeof val === "number" && Number.isFinite(val)) pts.push({ time: times[j], value: val });
        }
        if (!pts.length) continue;
        seriesPlans.push({
          key: `${inst.uid}:${outKey}`,
          uid: inst.uid,
          overlay: def.overlay,
          isHist: outKey === "hist",
          color: PALETTE[(ci * 3 + oi) % PALETTE.length],
          title: `${def.name}:${outKey}`,
          pts,
        });
        oi++;
      }
    }

    if (srvInds.length) {
      const results = await Promise.all(
        srvInds.map((inst) =>
          post("/api/qt/compute", { id: inst.id, bars: reqBars, params: inst.params }).then((r) => ({ inst, r })),
        ),
      );
      if (disposed || seq !== syncSeq || args !== lastArgs) return;

      for (let i = 0; i < results.length; i++) {
        const { inst, r } = results[i];
        if (errorOf(r) || !r.data?.result) continue;
        const res = r.data.result as Record<string, unknown>;
        if (inst.id === "vpvr" || inst.id === "svp" || inst.id === "frvp") {
          primPlans.push(inst);
          continue;
        }
        const entries = Object.entries(res).filter(([, v]) => Array.isArray(v));
        for (let oi = 0; oi < entries.length; oi++) {
          const [outKey, arr] = entries[oi] as [string, unknown[]];
          const color = PALETTE[(i * 3 + oi) % PALETTE.length];
          const pts = linePoints(times, arr.slice(early), Array.isArray(res.breaks) ? res.breaks.slice(early) : []);
          if (!pts.length) continue;
          seriesPlans.push({
            key: `${inst.uid}:${outKey}`,
            uid: inst.uid,
            overlay: inst.overlay,
            isHist: outKey === "hist",
            color,
            title: lineName(inst, outKey),
            pts,
          });
        }
      }
    }

    if (activeCmpSyms.length) {
      const firstClose = args.bars[args.day ?? 0]?.close ?? 0;
      const cmpReplies = await Promise.all(
        activeCmpSyms.map((sym) =>
          get(
            `/api/market/bars?symbol=${encodeURIComponent(sym)}&size=${encodeURIComponent(args.size === "1D" || args.size === "1W" || args.size === "1M" ? "1d" : args.size)}&span=${encodeURIComponent(args.span)}${args.source !== "ibkr" ? `&source=${encodeURIComponent(args.source)}` : ""}${args.ext ? "&ext=1" : ""}`,
          ).then((r) => ({ sym, r })),
        ),
      );
      if (disposed || seq !== syncSeq || args !== lastArgs) return;
      for (let ci = 0; ci < cmpReplies.length; ci++) {
        const { sym, r } = cmpReplies[ci];
        if (errorOf(r) || !Array.isArray(r.data?.bars) || !r.data.bars.length) continue;
        // Made bars are compared with bars made the same way, or their times would not line up.
        const made = args.tfLabel && args.tfLabel !== args.size ? resampleBars(r.data.bars as OhlcBar[], args.tfLabel) : (r.data.bars as OhlcBar[]);
        const from = toEpochSec(args.bars[0].time);
        const cBars = early ? made.filter((b) => toEpochSec(b.time) >= from) : made;
        const base = cBars[0]?.close;
        if (!(base > 0) || !(firstClose > 0)) continue;
        seriesPlans.push({
          key: `cmp:${sym}`,
          uid: `cmp:${sym}`,
          overlay: true,
          isHist: false,
          color: PALETTE[(ci + 1) % PALETTE.length],
          lineWidth: 2,
          priceScaleId: "compare",
          title: `${sym} %`,
          pts: cBars.map((b) => ({ time: b.time as Time, value: ((b.close - base) / base) * 100 })),
        });
      }
    }

    const layoutSig = JSON.stringify({
      s: seriesPlans.map((p) => `${p.key}|${p.overlay ? 0 : p.uid}|${p.isHist}`),
      p: primPlans.map((p) => p.uid),
    });

    if (
      args.inPlace &&
      lastChartRef === args.chart &&
      lastLayoutSig === layoutSig &&
      (seriesPlans.length > 0 || primPlans.length > 0) &&
      seriesPlans.length === seriesMap.size &&
      seriesPlans.every((p) => seriesMap.has(p.key))
    ) {
      for (const p of seriesPlans) {
        seriesMap.get(p.key)!.series.setData(p.pts);
      }
      return;
    }

    clearSeries(args.chart);
    const existingPanes = typeof (args.chart as any).panes === "function" ? (args.chart as any).panes().length : 1;
    let nextPane = Math.max(1, existingPanes);
    const paneForUid = new Map<string, number>();

    for (const inst of primPlans) {
      const prim = new VolumeProfilePrimitive(() => lastArgs?.chart ?? args.chart, () => (lastArgs ?? args).bars.slice((lastArgs ?? args).day ?? 0), inst.params);
      if (typeof (args.main as any).attachPrimitive === "function") {
        (args.main as any).attachPrimitive(prim);
        attachedPrims.push({ series: args.main, prim });
      }
    }

    for (const p of seriesPlans) {
      let pane = 0;
      if (!p.overlay) {
        pane = paneForUid.get(p.uid) ?? nextPane;
        if (!paneForUid.has(p.uid)) {
          paneForUid.set(p.uid, pane);
          ownedQtPanes.add(pane);
          nextPane++;
        }
      }
      const s = args.chart.addSeries(
        p.isHist ? HistogramSeries : LineSeries,
        {
          color: p.color,
          lineWidth: p.isHist ? undefined : (p.lineWidth ?? 1.5),
          priceLineVisible: false,
          ...(p.priceScaleId ? { priceScaleId: p.priceScaleId } : {}),
          title: p.title,
        } as any,
        pane,
      );
      s.setData(p.pts);
      addedSeries.push(s);
      seriesMap.set(p.key, { series: s, pane, uid: p.overlay ? undefined : p.uid });
    }

    const uidByPane = new Map<number, string>();
    for (const [uid, paneIdx] of paneForUid) {
      uidByPane.set(paneIdx, uid);
    }
    const panesCount = typeof (args.chart as any).panes === "function" ? (args.chart as any).panes().length : 1;
    const mergedRatios: (number | undefined)[] = [];
    const mergedFallbacks: (number | undefined)[] = [];
    for (let pi = 1; pi < panesCount; pi++) {
      const uid = uidByPane.get(pi);
      const r = (uid ? qtPaneRatios.get(uid) : undefined) ?? args.paneRatios?.[pi - 1];
      mergedRatios.push(r);
      const fb = args.paneHeights?.[pi - 1] ?? (uid || ownedQtPanes.has(pi) ? 90 : undefined);
      mergedFallbacks.push(fb);
    }
    balanceChartPanes(args.chart as any, { savedRatios: mergedRatios, fallbackHeightsPx: mergedFallbacks });

    lastChartRef = args.chart;
    lastLayoutSig = layoutSig;
  }

  function onPriceTick(sym: string, last: number, bid?: number | null, ask?: number | null, phase?: string | null) {
    if (disposed || !sym || !Number.isFinite(last) || last <= 0) return;
    dock.onTick(last);
    const res = evaluateQuasiRules(sym, { last, bid, ask, serverPhase: phase });
    for (const trig of res.triggered) showQuasiAlertBanner(trig);
    if (res.updated && lastArgs) {
      drawQuasiLines(lastArgs.main, lastArgs.symbol);
    }
    if (lastArgs && lastArgs.symbol.trim().toUpperCase() === sym.trim().toUpperCase() && lastArgs.bars.length) {
      for (const al of evaluateAlertRules(sym, withLead(lastArgs), last, dayOf(lastArgs), lastArgs.tfLabel ?? lastArgs.size)) {
        notifyAlertTriggered(al, last);
      }
    }
  }

  function openAlert(opts: { price?: number; label?: string } = {}) {
    const fallbackPx = lastArgs?.bars?.length ? lastArgs.bars[lastArgs.bars.length - 1].close : 0;
    openCreateAlertModal({
      symbol: lastArgs?.symbol ?? "",
      tf: lastArgs?.tfLabel ?? lastArgs?.size ?? "1D",
      lastPrice: typeof opts.price === "number" && Number.isFinite(opts.price) && opts.price > 0 ? opts.price : fallbackPx,
    });
  }

  function dispose() {
    disposed = true;
    syncSeq++;
    if (typeof window !== "undefined") window.removeEventListener(QUASI_EVENT, onQuasiChanged);
    if (typeof document !== "undefined") document.removeEventListener("keydown", onEsc);
    closeStudio();
    closeModal();
    dock.dispose();
    clearSeries(lastArgs?.chart);
    lastArgs = null;
  }

  function listActive(): QtIndInstance[] {
    return activeInds.map((x) => ({ ...x, params: { ...x.params } }));
  }

  function toggleHidden(uid: string) {
    const inst = activeInds.find((x) => x.uid === uid);
    if (!inst) return;
    inst.hidden = !inst.hidden;
    paintActive();
    saveInds();
  }

  function setAllHidden(hidden: boolean) {
    if (!activeInds.length) return;
    for (const inst of activeInds) inst.hidden = hidden;
    paintActive();
    saveInds();
  }

  return {
    indMenu,
    cmpBtn,
    dockBtn: dock.dockBtn,
    dockEl: dock.dockEl,
    sync,
    clear: clearSeries,
    onPriceTick,
    openAlert,
    listActive,
    toggleHidden,
    setAllHidden,
    setSuppressQuasiLines(on: boolean) {
      suppressQuasiLines = on;
      if (lastArgs) drawQuasiLines(lastArgs.main, lastArgs.symbol);
      else if (on) {
        detachQuasiLines?.();
        detachQuasiLines = null;
      }
    },
    dispose,
  };
}
