import {
  createChart,
  CandlestickSeries,
  ColorType,
  HistogramSeries,
  LineSeries,
  LineStyle,
  type IChartApi,
  type ISeriesApi,
  type SeriesType,
  type Time,
} from "lightweight-charts";
import { clear, h, hint } from "./ui";
import { ema, priceWords, volumeWords } from "./chartdata";
import {
  BACKGROUND_PRESETS,
  BACKGROUND_PRESET_LABELS,
  CANDLE_PALETTES,
  CANDLE_PRESETS,
  CANDLE_SPACING_PX,
  DEFAULT_CHART_SETTINGS,
  cloneChartSettings,
  diffChartSettings,
  getGlobalChartSettings,
  saveGlobalChartSettings,
  type BackgroundPreset,
  type CandlePreset,
  type CandleSpacing,
  type ChartSettings,
  type GridMode,
  type PartialChartSettings,
  type PriceAdjustment,
  type ReadoutStyle,
  type ScaleMode,
  type SessionHoursMode,
  type ShadingStrength,
  type TradeLabelPlacement,
  type VolumePlacement,
} from "./chartsettings";
import { HALTLINES_HELP, haltLinesOn, saveHaltLinesOn } from "./haltlines";
import { SR_CLOSENESS, SR_COUNTS, SR_HELP, SR_LOOKBACKS, loadSrOpts, saveSrOpts } from "./srzones";

export type SettingsTabId = "display" | "appearance" | "trade" | "axis";

export const SETTINGS_TABS: readonly { id: SettingsTabId; label: string }[] = [
  { id: "display", label: "Chart Display" },
  { id: "appearance", label: "Appearance" },
  { id: "trade", label: "Trade" },
  { id: "axis", label: "Axis" },
];

export const TRADE_TAB_NOTICE = "Display only. Open BUY/SELL or the Ticket to place, change or cancel an order.";

export interface ChartSettingsDialogContext {
  symbol: () => string;
  sizeLabel: () => string;
  priceAdjustmentSupported: () => boolean;
  effective: () => ChartSettings;
  hasOverrides: () => boolean;
  applyToThisChart: (next: PartialChartSettings | undefined) => void;
  resetThisChart: () => void;
  returnFocus?: HTMLElement | null;
}

export interface ChartSettingsDialogHandle {
  el: HTMLElement;
  close: () => void;
}

interface SampleBar {
  time: number;
  nyLabel: string;
  sess: "night" | "pre" | "regular" | "post";
  open: number;
  high: number;
  low: number;
  close: number;
  volume: number;
}

const SAMPLE_BARS: readonly SampleBar[] = [
  { time: 1780875000, nyLabel: "21:30 NY", sess: "night", open: 160.6, high: 161.0, low: 160.2, close: 160.8, volume: 18_000 },
  { time: 1780891200, nyLabel: "02:00 NY", sess: "night", open: 160.8, high: 161.3, low: 160.5, close: 161.1, volume: 22_000 },
  { time: 1780898400, nyLabel: "04:00 NY", sess: "pre", open: 161.1, high: 161.9, low: 160.9, close: 161.7, volume: 45_000 },
  { time: 1780911000, nyLabel: "07:30 NY", sess: "pre", open: 161.7, high: 162.4, low: 161.3, close: 162.1, volume: 68_000 },
  { time: 1780918200, nyLabel: "09:30 NY", sess: "regular", open: 162.2, high: 163.5, low: 161.8, close: 163.2, volume: 320_000 },
  { time: 1780921800, nyLabel: "10:30 NY", sess: "regular", open: 163.2, high: 163.6, low: 162.3, close: 162.6, volume: 240_000 },
  { time: 1780927200, nyLabel: "12:00 NY", sess: "regular", open: 162.6, high: 164.3, low: 162.4, close: 164.0, volume: 290_000 },
  { time: 1780932600, nyLabel: "13:30 NY", sess: "regular", open: 164.0, high: 165.4, low: 163.7, close: 164.9, volume: 350_000 },
  { time: 1780938000, nyLabel: "15:00 NY", sess: "regular", open: 164.9, high: 165.1, low: 164.1, close: 164.6, volume: 275_000 },
  { time: 1780941600, nyLabel: "16:00 NY", sess: "post", open: 164.6, high: 165.0, low: 164.2, close: 164.8, volume: 72_000 },
  { time: 1780948800, nyLabel: "18:00 NY", sess: "post", open: 164.8, high: 165.2, low: 164.4, close: 164.5, volume: 41_000 },
];

const SAMPLE_NEWS = {
  barTime: 1780927200,
  headline: "Sample filing headline: quarterly deliveries above prior guidance",
  source: "SEC · SAMPLE",
  nyTime: "12:04 NY",
};

const CROSSHAIR_NORMAL = 0;
const CROSSHAIR_HIDDEN = 2;
const PRICE_SCALE_NORMAL = 0;
const PRICE_SCALE_LOG = 1;

export function sessionShadingColor(sess: "pre" | "post" | "night", strength: ShadingStrength): string {
  const alpha = strength === "medium" ? 0.18 : 0.09;
  if (sess === "pre") return `rgba(95,211,255,${alpha})`;
  if (sess === "post") return `rgba(214,166,255,${alpha})`;
  return `rgba(255,176,0,${strength === "medium" ? 0.15 : 0.07})`;
}

export function prefersReducedMotion(): boolean {
  try {
    return typeof window !== "undefined" && typeof window.matchMedia === "function" && window.matchMedia("(prefers-reduced-motion: reduce)").matches;
  } catch {
    return false;
  }
}

let currentDialog: ChartSettingsDialogHandle | null = null;

export function openChartSettingsDialog(ctx: ChartSettingsDialogContext): ChartSettingsDialogHandle {
  currentDialog?.close();
  for (const old of document.querySelectorAll(".cs-back")) old.remove();

  let activeTab: SettingsTabId = "display";
  let committed: ChartSettings = cloneChartSettings(ctx.effective());
  let draft: ChartSettings = cloneChartSettings(committed);
  let warnedUnapplied = false;
  let closed = false;
  let sampleNewsOpen = false;

  const sayEl = h("div", { class: "cs-say small", role: "status", "aria-live": "polite" });
  const tell = (...parts: (Node | string)[]) => clear(sayEl, ...parts);

  const pvTitle = h("span", { class: "cyan cs-pv-title" });
  const pvRead = h("div", { class: "cv-read cs-pv-read small" });
  const pvBox = h("div", { class: "cs-pv-box", role: "img", "aria-label": "Sample chart live preview" });
  const pvOverlay = h("div", { class: "cs-pv-overlay" });
  const pvMeta = h("div", { class: "cs-pv-meta dim small" });
  const pvWrap = h(
    "div",
    { class: "cs-preview", "aria-label": "Live sample preview" },
    h("div", { class: "cat-pv-head" }, pvTitle, h("span", { class: "cat-sample" }, "SAMPLE")),
    pvRead,
    pvBox,
    pvMeta,
  );

  let pvChart: IChartApi | null = null;
  let pvSeries: ISeriesApi<SeriesType>[] = [];

  function clearPreviewSeries() {
    if (!pvChart) return;
    for (const s of pvSeries) pvChart.removeSeries(s);
    pvSeries = [];
    for (let i = pvChart.panes().length - 1; i > 0; i--) pvChart.removePane(i);
  }

  function filteredSampleBars(mode: SessionHoursMode): SampleBar[] {
    if (mode === "regular") return SAMPLE_BARS.filter((b) => b.sess === "regular");
    if (mode === "extended") return SAMPLE_BARS.filter((b) => b.sess !== "night");
    return [...SAMPLE_BARS];
  }

  function renderPreview() {
    if (closed) return;
    const sym = ctx.symbol() || "SPY";
    const sz = ctx.sizeLabel() || "5m";
    clear(pvTitle, `PREVIEW · ${sym} · ${sz}`);

    const bars = filteredSampleBars(draft.axis.sessionHours);
    const pal = CANDLE_PALETTES[draft.appearance.candlePreset];
    const gMode = draft.appearance.grid;
    const vVis = gMode === "both" || gMode === "vertical";
    const hVis = gMode === "both" || gMode === "horizontal";

    if (!pvChart) {
      pvChart = createChart(pvBox, {
        autoSize: true,
        layout: {
          background: { type: ColorType.Solid, color: draft.appearance.background },
          textColor: "#9a9a9a",
          fontFamily: "IBM Plex Mono, monospace",
          fontSize: 10,
        },
        grid: {
          vertLines: { color: "#161616", visible: vVis },
          horzLines: { color: "#161616", visible: hVis },
        },
        crosshair: {
          mode: draft.display.crosshair ? CROSSHAIR_NORMAL : CROSSHAIR_HIDDEN,
        },
        rightPriceScale: { borderColor: "#2a2a2a" },
        timeScale: { borderColor: "#2a2a2a", timeVisible: true, secondsVisible: false, barSpacing: CANDLE_SPACING_PX[draft.display.candleSpacing] },
      });
      pvBox.append(pvOverlay);
    } else {
      pvChart.applyOptions?.({
        layout: { background: { type: ColorType.Solid, color: draft.appearance.background }, textColor: "#9a9a9a", fontFamily: "IBM Plex Mono, monospace", fontSize: 10 },
        grid: { vertLines: { color: "#161616", visible: vVis }, horzLines: { color: "#161616", visible: hVis } },
        crosshair: { mode: draft.display.crosshair ? CROSSHAIR_NORMAL : CROSSHAIR_HIDDEN },
      });
      pvChart.timeScale().applyOptions?.({ barSpacing: CANDLE_SPACING_PX[draft.display.candleSpacing], timeVisible: true, secondsVisible: false });
    }
    pvBox.style.backgroundColor = draft.appearance.background;
    pvChart.priceScale?.("right")?.applyOptions?.({
      mode: draft.axis.scaleMode === "logarithmic" ? PRICE_SCALE_LOG : PRICE_SCALE_NORMAL,
    });

    clearPreviewSeries();
    const addS = (def: any, opts: any, data: any[], pane = 0) => {
      const s = pvChart!.addSeries(def, opts, pane) as ISeriesApi<SeriesType>;
      s.setData(data);
      pvSeries.push(s);
      return s;
    };

    const shadePoints = bars.flatMap((b) => {
      if (b.sess === "pre" && draft.appearance.preMarketShading) {
        return [{ time: b.time as Time, value: 1, color: sessionShadingColor("pre", draft.appearance.shadingStrength) }];
      }
      if (b.sess === "post" && draft.appearance.afterHoursShading) {
        return [{ time: b.time as Time, value: 1, color: sessionShadingColor("post", draft.appearance.shadingStrength) }];
      }
      if (b.sess === "night" && draft.appearance.overnightShading) {
        return [{ time: b.time as Time, value: 1, color: sessionShadingColor("night", draft.appearance.shadingStrength) }];
      }
      return [];
    });
    if (shadePoints.length > 0) {
      addS(HistogramSeries, { priceScaleId: "sess", lastValueVisible: false, priceLineVisible: false }, shadePoints).priceScale().applyOptions({
        scaleMargins: { top: 0, bottom: 0 },
      });
    }

    const main = addS(
      CandlestickSeries,
      {
        upColor: pal.up,
        downColor: pal.down,
        borderVisible: false,
        wickUpColor: pal.up,
        wickDownColor: pal.down,
        priceLineStyle: LineStyle.Dotted,
      },
      bars.map((b) => ({ time: b.time as Time, open: b.open, high: b.high, low: b.low, close: b.close })),
    );

    const closes = bars.map((b) => b.close);
    const emaVals = ema(closes, 5);
    addS(
      LineSeries,
      {
        color: "#ffcf5c",
        lineWidth: 1,
        priceLineVisible: false,
        crosshairMarkerVisible: false,
        lastValueVisible: draft.axis.lastIndicatorValues,
      },
      bars.flatMap((b, i) => (emaVals[i] === null ? [] : [{ time: b.time as Time, value: emaVals[i] as number }])),
    );

    if (draft.display.volumePlacement !== "off") {
      const volPane = draft.display.volumePlacement === "overlaid" ? 0 : 1;
      const vs = addS(
        HistogramSeries,
        { priceFormat: { type: "volume" }, priceScaleId: "vol", lastValueVisible: false, priceLineVisible: false },
        bars.map((b) => ({ time: b.time as Time, value: b.volume, color: b.close >= b.open ? pal.volUp : pal.volDown })),
        volPane,
      );
      vs.priceScale().applyOptions({
        scaleMargins: draft.display.volumePlacement === "overlaid" ? { top: 0.8, bottom: 0 } : { top: 0.1, bottom: 0 },
      });
      if (volPane === 1) pvChart.panes()[1]?.setHeight(52);
    }

    if (draft.axis.bidAskLines) {
      main.createPriceLine({ price: 164.45, color: pal.up, lineStyle: LineStyle.Dotted, lineWidth: 1, axisLabelVisible: true, title: "BID" });
      main.createPriceLine({ price: 164.65, color: pal.down, lineStyle: LineStyle.Dotted, lineWidth: 1, axisLabelVisible: true, title: "ASK" });
    }
    if (draft.axis.openPrevCloseLines) {
      main.createPriceLine({ price: 162.2, color: "#5fd3ff", lineStyle: LineStyle.Dotted, lineWidth: 1, axisLabelVisible: true, title: "OPEN" });
      main.createPriceLine({ price: 161.4, color: "#9a9a9a", lineStyle: LineStyle.Dotted, lineWidth: 1, axisLabelVisible: true, title: "PREV CLOSE" });
    }
    pvChart.timeScale().fitContent?.();

    const last = bars[bars.length - 1];
    const prev = bars.length > 1 ? bars[bars.length - 2].close : last.open;
    const diff = last.close - prev;
    const pct = (Math.abs(diff) / prev) * 100;
    const chgWord = `${diff >= 0 ? "▲ UP" : "▼ DOWN"} ${Math.abs(diff).toFixed(2)} (${pct.toFixed(2)}%)`;
    const chgColor = diff >= 0 ? pal.up : pal.down;

    const showTopRead = !draft.display.crosshair || draft.display.readoutStyle === "top_bar" || draft.display.readoutStyle === "both";
    pvRead.hidden = !showTopRead;
    clear(
      pvRead,
      h("span", { class: "dim" }, last.nyLabel),
      h("span", {}, "O ", h("b", {}, priceWords(last.open))),
      h("span", {}, "H ", h("b", {}, priceWords(last.high))),
      h("span", {}, "L ", h("b", {}, priceWords(last.low))),
      h("span", {}, "C ", h("b", {}, priceWords(last.close))),
      h("span", { class: "cs-chg", style: `color:${chgColor}` }, chgWord),
      h("span", {}, "Vol ", h("b", {}, volumeWords(last.volume))),
    );

    clear(pvOverlay);
    if (draft.appearance.watermark) {
      pvOverlay.append(h("div", { class: "cv-watermark" }, `${sym} · ${sz}`));
    }
    if (draft.display.crosshair && (draft.display.readoutStyle === "floating_box" || draft.display.readoutStyle === "both")) {
      pvOverlay.append(
        h(
          "div",
          { class: "cv-float-read", style: "left:10px;top:10px" },
          h("div", { class: "dim" }, last.nyLabel),
          h("div", {}, `O ${priceWords(last.open)} · H ${priceWords(last.high)} · L ${priceWords(last.low)} · C ${priceWords(last.close)}`),
          h("div", { style: `color:${chgColor}` }, chgWord),
        ),
      );
    }
    if (draft.display.highLowMarks) {
      const hi = Math.max(...bars.map((b) => b.high));
      const lo = Math.min(...bars.map((b) => b.low));
      pvOverlay.append(
        h("div", { class: "cv-hl-mark cv-hl-high", style: `top:14%;color:${pal.up}` }, `▲ H ${hi.toFixed(2)}`),
        h("div", { class: "cv-hl-mark cv-hl-low", style: `bottom:22%;color:${pal.down}` }, `▼ L ${lo.toFixed(2)}`),
      );
    }
    if (draft.display.sessionMarkers) {
      const tags: string[] = [];
      for (let i = 0; i < bars.length; i++) {
        if (i === 0 || bars[i].sess !== bars[i - 1].sess) {
          const code = bars[i].sess === "pre" ? "PRE" : bars[i].sess === "regular" ? "REG" : bars[i].sess === "post" ? "POST" : "ON";
          tags.push(code);
        }
      }
      pvOverlay.append(
        h(
          "div",
          { class: "cs-pv-sess-row" },
          ...tags.map((t) => h("span", { class: "cv-sess-tag" }, t)),
        ),
      );
    }
    if (draft.display.newsMarkers) {
      const nBtn = h(
        "button",
        {
          type: "button",
          class: "cv-news-pin",
          title: "Sample news event",
          "aria-label": "Sample news event",
          "aria-expanded": String(sampleNewsOpen),
          style: "left:54%;bottom:8px",
          onclick: (e: Event) => {
            e.stopPropagation();
            sampleNewsOpen = !sampleNewsOpen;
            renderPreview();
          },
        },
        "N",
      );
      pvOverlay.append(nBtn);
      if (sampleNewsOpen) {
        pvOverlay.append(
          h(
            "div",
            { class: "cv-news-pop", role: "dialog", "aria-label": "Sample news headline", style: "left:12px;bottom:34px" },
            h("div", { class: "cv-news-meta dim small" }, `${SAMPLE_NEWS.nyTime} · ${SAMPLE_NEWS.source}`),
            h("div", { class: "cv-news-hl" }, SAMPLE_NEWS.headline),
          ),
        );
      }
    }
    if (draft.appearance.liveOpenBarHighlight) {
      const reduced = prefersReducedMotion();
      pvOverlay.append(
        h(
          "span",
          { class: `cv-openbar-dot${reduced ? " reduced" : ""}`, style: `right:64px;top:36%;border-color:${pal.up};color:${pal.up}` },
          "● OPEN BAR",
        ),
      );
    }
    if (draft.axis.barCloseCountdown) {
      pvOverlay.append(h("span", { class: "cv-countdown-tag", style: "right:4px;top:36%" }, `${last.close.toFixed(2)} · 02:14`));
    }

    const sideCls = draft.trade.labelPlacement === "right" ? "right" : "left";
    const passiveGroup = h("div", { class: `cv-passive-marks cs-pv-passive ${sideCls}` });
    if (draft.trade.costBasisLine) {
      passiveGroup.append(
        h(
          "div",
          { class: "cv-pmark cost", style: "top:58%" },
          h("span", { class: "cv-pmark-lbl", style: `color:${pal.up}` }, "AVG 161.80 · 25 sh · ▲ +1.73%"),
        ),
      );
    }
    if (draft.trade.openOrderLines) {
      passiveGroup.append(
        h(
          "div",
          { class: "cv-pmark buy", style: "top:72%" },
          h("span", { class: "cv-pmark-lbl", style: `color:${pal.up}` }, "▲ BUY 10 LMT @ 160.50"),
        ),
        h(
          "div",
          { class: "cv-pmark sell", style: "top:24%" },
          h("span", { class: "cv-pmark-lbl", style: `color:${pal.down}` }, "▼ SELL 25 LMT @ 165.00"),
        ),
      );
    }
    if (draft.trade.optionPositions) {
      passiveGroup.append(
        h(
          "div",
          { class: "cv-pmark opt", style: "top:30%" },
          h("span", { class: "cv-pmark-lbl" }, "OPT 165C ×2 · 2026-12-18"),
        ),
      );
    }
    if (passiveGroup.childNodes.length > 0) pvOverlay.append(passiveGroup);

    clear(
      pvMeta,
      `${CANDLE_PALETTES[draft.appearance.candlePreset].label} · ${draft.axis.scaleMode === "logarithmic" ? "Log scale" : "Linear scale"} · ${draft.axis.sessionHours === "overnight" ? "Overnight/24H" : draft.axis.sessionHours === "extended" ? "Extended" : "Regular"} · Zero network calls`,
    );
  }

  function onDraftEdited() {
    warnedUnapplied = false;
    tell("");
    renderPreview();
    syncFooter();
  }

  function checkRow(
    labelWords: string,
    checked: boolean,
    onChange: (next: boolean) => void,
    opts: { key: string; explain?: string; disabled?: boolean; badge?: string } = { key: labelWords },
  ): HTMLElement {
    const input = h("input", {
      type: "checkbox",
      checked: checked ? "checked" : undefined,
      disabled: opts.disabled ? "disabled" : undefined,
      "data-setting": opts.key,
    }) as HTMLInputElement;
    input.checked = checked;
    input.disabled = Boolean(opts.disabled);
    input.addEventListener("change", () => {
      onChange(input.checked);
      onDraftEdited();
    });
    return h(
      "label",
      { class: `cs-row cs-check${opts.disabled ? " is-disabled" : ""}` },
      input,
      h("span", { class: "cs-lbl" }, labelWords),
      opts.badge ? h("span", { class: "cat-needs" }, opts.badge) : null,
      opts.explain ? hint(opts.explain, labelWords) : null,
    );
  }

  function selectRow<T extends string>(
    labelWords: string,
    value: T,
    choices: readonly [T, string][],
    onChange: (next: T) => void,
    opts: { key: string; explain?: string; disabled?: boolean; badge?: string } = { key: labelWords },
  ): HTMLElement {
    const sel = h(
      "select",
      {
        "aria-label": labelWords,
        "data-setting": opts.key,
        disabled: opts.disabled ? "disabled" : undefined,
      },
      ...choices.map(([k, text]) => h("option", { value: k, selected: k === value ? "selected" : undefined }, text)),
    ) as HTMLSelectElement;
    sel.value = value;
    sel.disabled = Boolean(opts.disabled);
    sel.addEventListener("change", () => {
      if (choices.some(([k]) => k === sel.value)) {
        onChange(sel.value as T);
        onDraftEdited();
      }
    });
    return h(
      "div",
      { class: `cs-row cs-select${opts.disabled ? " is-disabled" : ""}` },
      h("span", { class: "cs-lbl" }, labelWords, opts.explain ? hint(opts.explain, labelWords) : null),
      h("span", { class: "cs-ctl" }, sel, opts.badge ? h("span", { class: "cat-needs" }, opts.badge) : null),
    );
  }

  const formHost = h("div", { class: "cs-form", role: "tabpanel" });

  function srRows(): HTMLElement[] {
    const o = loadSrOpts();
    const pick = <T extends number>(list: readonly T[], words: (v: T) => string) => list.map((v) => [String(v), words(v)] as [string, string]);
    return [
      selectRow("S/R zones each side", String(o.count), pick(SR_COUNTS, String), (v) => saveSrOpts({ ...loadSrOpts(), count: Number(v) }), {
        key: "sr.count",
        explain: SR_HELP,
      }),
      selectRow("S/R lookback (bars)", String(o.lookback), pick(SR_LOOKBACKS, String), (v) => saveSrOpts({ ...loadSrOpts(), lookback: Number(v) }), {
        key: "sr.lookback",
      }),
      selectRow("S/R closeness (× ATR)", String(o.closeness), pick(SR_CLOSENESS, String), (v) => saveSrOpts({ ...loadSrOpts(), closeness: Number(v) }), {
        key: "sr.closeness",
      }),
    ];
  }

  function renderTabForm() {
    formHost.setAttribute("aria-labelledby", `cs-tab-${activeTab}`);
    if (activeTab === "display") {
      const readoutChoices: [ReadoutStyle, string][] = [
        ["top_bar", "Top bar"],
        ["floating_box", "Floating box"],
        ["both", "Both"],
      ];
      const spacingChoices: [CandleSpacing, string][] = [
        ["tight", "Tight"],
        ["normal", "Normal"],
        ["wide", "Wide"],
      ];
      const volChoices: [VolumePlacement, string][] = [
        ["separate_pane", "Separate pane"],
        ["overlaid", "Overlaid on price (bottom 20%)"],
        ["off", "Off"],
      ];
      clear(
        formHost,
        checkRow("Show crosshair", draft.display.crosshair, (v) => (draft.display.crosshair = v), {
          key: "display.crosshair",
        }),
        selectRow("Data readout style", draft.display.readoutStyle, readoutChoices, (v) => (draft.display.readoutStyle = v), {
          key: "display.readoutStyle",
        }),
        selectRow("Candle spacing", draft.display.candleSpacing, spacingChoices, (v) => (draft.display.candleSpacing = v), {
          key: "display.candleSpacing",
        }),
        checkRow("High / Low price marks (▲ H / ▼ L)", draft.display.highLowMarks, (v) => (draft.display.highLowMarks = v), {
          key: "display.highLowMarks",
        }),
        selectRow("Volume placement", draft.display.volumePlacement, volChoices, (v) => (draft.display.volumePlacement = v), {
          key: "display.volumePlacement",
        }),
        checkRow("Intraday session markers (PRE / REG / POST / ON)", draft.display.sessionMarkers, (v) => (draft.display.sessionMarkers = v), {
          key: "display.sessionMarkers",
        }),
        checkRow("News markers (N)", draft.display.newsMarkers, (v) => (draft.display.newsMarkers = v), {
          key: "display.newsMarkers",
        }),
        // Applied at once and kept in this browser, as the S/R rows are.
        checkRow("Halt lines", haltLinesOn(), saveHaltLinesOn, { key: "haltlines", explain: HALTLINES_HELP }),
        ...srRows(),
        checkRow("Earnings markers", false, () => {}, { key: "display.earnings", disabled: true, badge: "needs: corporate actions feed" }),
        checkRow("Dividends markers", false, () => {}, { key: "display.dividends", disabled: true, badge: "needs: corporate actions feed" }),
        checkRow("Splits markers", false, () => {}, { key: "display.splits", disabled: true, badge: "needs: corporate actions feed" }),
        checkRow("Futures contract switch", false, () => {}, { key: "display.futuresSwitch", disabled: true, badge: "needs: futures feed" }),
      );
      return;
    }

    if (activeTab === "appearance") {
      const gridChoices: [GridMode, string][] = [
        ["both", "Both"],
        ["horizontal", "Horizontal only"],
        ["vertical", "Vertical only"],
        ["off", "Off"],
      ];
      const bgChoices: [BackgroundPreset, string][] = BACKGROUND_PRESETS.map((bg) => [bg, BACKGROUND_PRESET_LABELS[bg]]);
      const strengthChoices: [ShadingStrength, string][] = [
        ["subtle", "Subtle"],
        ["medium", "Medium"],
      ];
      const candleChoices: [CandlePreset, string][] = CANDLE_PRESETS.map((k) => [k, `${CANDLE_PALETTES[k].label} (▲ UP / ▼ DOWN)`]);
      clear(
        formHost,
        selectRow("Grid lines", draft.appearance.grid, gridChoices, (v) => (draft.appearance.grid = v), { key: "appearance.grid" }),
        checkRow("Background watermark (SYMBOL · BAR SIZE)", draft.appearance.watermark, (v) => (draft.appearance.watermark = v), {
          key: "appearance.watermark",
        }),
        selectRow("Background colour", draft.appearance.background, bgChoices, (v) => (draft.appearance.background = v), {
          key: "appearance.background",
        }),
        selectRow("Candle colour preset", draft.appearance.candlePreset, candleChoices, (v) => (draft.appearance.candlePreset = v), {
          key: "appearance.candlePreset",
        }),
        checkRow("Live open-bar highlight", draft.appearance.liveOpenBarHighlight, (v) => (draft.appearance.liveOpenBarHighlight = v), {
          key: "appearance.liveOpenBarHighlight",
        }),
        checkRow("Pre-market shading (4:00–9:30 am ET)", draft.appearance.preMarketShading, (v) => (draft.appearance.preMarketShading = v), {
          key: "appearance.preMarketShading",
        }),
        checkRow("After-hours shading (4:00–8:00 pm ET)", draft.appearance.afterHoursShading, (v) => (draft.appearance.afterHoursShading = v), {
          key: "appearance.afterHoursShading",
        }),
        checkRow("Overnight shading (8:00 pm–4:00 am ET)", draft.appearance.overnightShading, (v) => (draft.appearance.overnightShading = v), {
          key: "appearance.overnightShading",
        }),
        selectRow("Shading strength", draft.appearance.shadingStrength, strengthChoices, (v) => (draft.appearance.shadingStrength = v), {
          key: "appearance.shadingStrength",
        }),
      );
      return;
    }

    if (activeTab === "trade") {
      const placeChoices: [TradeLabelPlacement, string][] = [
        ["left", "Left edge"],
        ["right", "Right edge"],
      ];
      clear(
        formHost,
        h("p", { class: "note warn cs-trade-notice" }, TRADE_TAB_NOTICE),
        checkRow("Cost basis line", draft.trade.costBasisLine, (v) => (draft.trade.costBasisLine = v), {
          key: "trade.costBasisLine",
        }),
        checkRow("Open orders on chart", draft.trade.openOrderLines, (v) => (draft.trade.openOrderLines = v), {
          key: "trade.openOrderLines",
        }),
        checkRow("Option positions on stock chart", draft.trade.optionPositions, (v) => (draft.trade.optionPositions = v), {
          key: "trade.optionPositions",
        }),
        selectRow("Label placement", draft.trade.labelPlacement, placeChoices, (v) => (draft.trade.labelPlacement = v), {
          key: "trade.labelPlacement",
        }),
      );
      return;
    }

    const sessChoices: [SessionHoursMode, string][] = [
      ["regular", "Regular (9:30 am–4:00 pm ET)"],
      ["extended", "Extended (4:00 am–8:00 pm ET)"],
      ["overnight", "Overnight / 24H (8:00 pm–4:00 am ET)"],
    ];
    const scaleChoices: [ScaleMode, string][] = [
      ["linear", "Linear"],
      ["logarithmic", "Logarithmic"],
    ];
    const adjChoices: [PriceAdjustment, string][] = [
      ["as_traded", "As traded"],
      ["dividend_adjusted", "Dividend-adjusted"],
    ];
    const adjOk = ctx.priceAdjustmentSupported();
    clear(
      formHost,
      selectRow("X-axis session hours", draft.axis.sessionHours, sessChoices, (v) => (draft.axis.sessionHours = v), {
        key: "axis.sessionHours",
      }),
      selectRow("Y-axis scale mode", draft.axis.scaleMode, scaleChoices, (v) => (draft.axis.scaleMode = v), {
        key: "axis.scaleMode",
      }),
      selectRow("Price adjustment", draft.axis.priceAdjustment, adjChoices, (v) => (draft.axis.priceAdjustment = v), {
        key: "axis.priceAdjustment",
        disabled: !adjOk,
        badge: adjOk ? undefined : "Controlled by data source",
      }),
      checkRow("Bar-close countdown", draft.axis.barCloseCountdown, (v) => (draft.axis.barCloseCountdown = v), {
        key: "axis.barCloseCountdown",
      }),
      checkRow("Last indicator values on Y-axis", draft.axis.lastIndicatorValues, (v) => (draft.axis.lastIndicatorValues = v), {
        key: "axis.lastIndicatorValues",
      }),
      checkRow("Bid and Ask lines", draft.axis.bidAskLines, (v) => (draft.axis.bidAskLines = v), {
        key: "axis.bidAskLines",
      }),
      checkRow("Day Open and Prior Close lines", draft.axis.openPrevCloseLines, (v) => (draft.axis.openPrevCloseLines = v), {
        key: "axis.openPrevCloseLines",
      }),
    );
  }

  const tabBtns = new Map<SettingsTabId, HTMLButtonElement>();
  const tabList = h(
    "div",
    { class: "cs-tabs", role: "tablist", "aria-label": "Chart settings sections" },
    ...SETTINGS_TABS.map((t) => {
      const b = h(
        "button",
        {
          type: "button",
          id: `cs-tab-${t.id}`,
          class: "cs-tab",
          role: "tab",
          "aria-selected": String(t.id === activeTab),
          tabindex: t.id === activeTab ? "0" : "-1",
          "data-tab": t.id,
          onclick: () => selectTab(t.id, false),
        },
        t.label,
      ) as HTMLButtonElement;
      tabBtns.set(t.id, b);
      return b;
    }),
  );

  tabList.addEventListener("keydown", (e) => {
    const ids = SETTINGS_TABS.map((t) => t.id);
    const idx = ids.indexOf(activeTab);
    if (e.key === "ArrowDown" || e.key === "ArrowRight") {
      e.preventDefault();
      selectTab(ids[(idx + 1) % ids.length], true);
    } else if (e.key === "ArrowUp" || e.key === "ArrowLeft") {
      e.preventDefault();
      selectTab(ids[(idx - 1 + ids.length) % ids.length], true);
    } else if (e.key === "Home") {
      e.preventDefault();
      selectTab(ids[0], true);
    } else if (e.key === "End") {
      e.preventDefault();
      selectTab(ids[ids.length - 1], true);
    }
  });

  function selectTab(id: SettingsTabId, focusBtn: boolean) {
    activeTab = id;
    for (const [k, b] of tabBtns) {
      const on = k === id;
      b.setAttribute("aria-selected", String(on));
      b.tabIndex = on ? 0 : -1;
      if (on && focusBtn) b.focus();
    }
    renderTabForm();
  }

  const resetDefaultsBtn = h(
    "button",
    {
      type: "button",
      class: "mini cs-btn-defaults",
      onclick: () => {
        draft = cloneChartSettings(DEFAULT_CHART_SETTINGS);
        warnedUnapplied = false;
        renderTabForm();
        renderPreview();
        syncFooter();
        tell("Preview reset to built-in defaults. Press Apply to This Chart or Save as Default to keep.");
      },
    },
    "Reset to Defaults",
  ) as HTMLButtonElement;

  const resetChartBtn = h(
    "button",
    {
      type: "button",
      class: "mini cs-btn-reset-chart",
      onclick: () => {
        ctx.resetThisChart();
        committed = cloneChartSettings(ctx.effective());
        draft = cloneChartSettings(committed);
        warnedUnapplied = false;
        renderTabForm();
        renderPreview();
        syncFooter();
        tell("Cleared overrides on this chart: now following global defaults.");
      },
    },
    "Reset This Chart",
  ) as HTMLButtonElement;

  const applyChartBtn = h(
    "button",
    {
      type: "button",
      class: "mini cs-btn-apply",
      onclick: () => {
        const nextOv = diffChartSettings(draft, getGlobalChartSettings());
        ctx.applyToThisChart(nextOv);
        committed = cloneChartSettings(ctx.effective());
        draft = cloneChartSettings(committed);
        warnedUnapplied = false;
        syncFooter();
        tell(nextOv ? "Applied as an override on this chart only." : "Matches global defaults: overrides cleared on this chart.");
      },
    },
    "Apply to This Chart",
  ) as HTMLButtonElement;

  const saveDefaultBtn = h(
    "button",
    {
      type: "button",
      class: "mini cs-btn-save-default",
      onclick: async () => {
        saveDefaultBtn.disabled = true;
        const res = await saveGlobalChartSettings(draft);
        saveDefaultBtn.disabled = false;
        if (closed) return;
        if (!res.ok) {
          tell(h("span", { class: "bad" }, `Could not save default: ${res.error}`));
          return;
        }
        ctx.applyToThisChart(undefined);
        committed = cloneChartSettings(ctx.effective());
        draft = cloneChartSettings(committed);
        warnedUnapplied = false;
        syncFooter();
        tell("Saved as global default for all charts (local overrides on this chart cleared).");
      },
    },
    "Save as Default",
  ) as HTMLButtonElement;

  const doneBtn = h(
    "button",
    {
      type: "button",
      class: "mini primary cs-btn-done",
      onclick: () => {
        const unapplied = JSON.stringify(draft) !== JSON.stringify(committed);
        if (unapplied && !warnedUnapplied) {
          warnedUnapplied = true;
          const discardBtn = h(
            "button",
            {
              type: "button",
              class: "mini cs-btn-discard",
              onclick: () => close(),
            },
            "Discard & close",
          );
          tell("Unapplied changes in preview: press Apply to This Chart, Save as Default, or ", discardBtn);
          return;
        }
        close();
      },
    },
    "Done",
  ) as HTMLButtonElement;

  function syncFooter() {
    resetChartBtn.hidden = !ctx.hasOverrides();
  }

  const closeX = h(
    "button",
    {
      type: "button",
      class: "quiet mini cs-close",
      "aria-label": "Close chart settings",
      title: "Close",
      onclick: () => close(),
    },
    "×",
  );

  const dialog = h(
    "div",
    { class: "lib cs-dialog", role: "dialog", "aria-modal": "true", "aria-label": "Chart settings" },
    h("div", { class: "lib-head cs-head" }, h("h2", {}, "CHART SETTINGS"), closeX),
    h("div", { class: "cs-body" }, h("div", { class: "cs-left" }, tabList, formHost), pvWrap),
    sayEl,
    h("div", { class: "cs-foot" }, resetDefaultsBtn, resetChartBtn, applyChartBtn, saveDefaultBtn, doneBtn),
  );

  const backdrop = h("div", { class: "lib-back cs-back" }, dialog);
  backdrop.addEventListener("click", (e) => {
    if (e.target === backdrop) close();
  });

  const onKeyDown = (e: KeyboardEvent) => {
    if (e.key !== "Escape") return;
    if (document.querySelector(".hint.open")) return;
    e.preventDefault();
    e.stopPropagation();
    close();
  };
  window.addEventListener("keydown", onKeyDown, true);

  function close() {
    if (closed) return;
    closed = true;
    window.removeEventListener("keydown", onKeyDown, true);
    clearPreviewSeries();
    pvChart?.remove();
    pvChart = null;
    backdrop.remove();
    if (currentDialog === handle) currentDialog = null;
    ctx.returnFocus?.focus?.();
  }

  document.body.append(backdrop);
  renderTabForm();
  syncFooter();
  renderPreview();
  queueMicrotask(() => tabBtns.get(activeTab)?.focus());

  const handle: ChartSettingsDialogHandle = { el: backdrop, close };
  currentDialog = handle;
  return handle;
}
