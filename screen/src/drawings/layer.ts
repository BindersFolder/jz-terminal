import type { IChartApi, ISeriesApi, Logical, SeriesType } from "lightweight-charts";
import { price as fmtPrice } from "../fmt";
import { h, num } from "../ui";
import {
  authorLabel,
  cents,
  editable,
  findById,
  indexOfDate,
  pointCount,
  TIMEFRAME,
  INTRA_TIMEFRAME,
  timeMs,
  priceAtLatest,
  snap,
  type Bar,
  type Draft,
  type Drawing,
  type Kind,
  type Overlay,
  type Point,
} from "./model";
import { HOURS, SIZE_SECS, holdingIndex, measure, measureWords, overlayOnBars, type IntraSize } from "../chartdata";
import {
  FIB_LEVELS,
  JzDrawingsPrimitive,
  barTimeToUtc,
  constrain45,
  formatDrawPrice,
  handleAtDrawing,
  hitTestDrawing,
  logicalOfUtc,
  longShortLevels,
  snapToOHLC,
  utcOfLogical,
  type DrawingCoordContext,
  type JzExtKind,
  type JzToolId,
  type QtDrawPoint,
  type QtDrawingItem,
  type RenderableDrawing,
} from "../qtdrawings";

export type Tool = "none" | "select" | "ruler" | Kind | JzExtKind;

export type Selection =
  | { kind: "server"; id: number }
  | { kind: "qt"; id: string }
  | null;

export interface RawBarLike {
  time: string | number;
  utc?: number;
  open: number;
  high: number;
  low: number;
  close: number;
}

export interface Frame {
  series: ISeriesApi<SeriesType>;
  bars: Bar[];
  daily: Bar[];
  rawBars?: RawBarLike[];
  aggregated: boolean;
  readonly: boolean;
  levelsOnly?: boolean;
  timeframe?: string;
  barSecs?: number;
}

export interface LayerHooks {
  onDraft(d: Draft, screenAt?: { x: number; y: number }): void;
  onMove(id: number, points: Point[]): void;
  onSelect(id: number | null): void;
  onQtCreate?(item: Omit<QtDrawingItem, "id">): void;
  onQtUpdate?(id: string, patch: Partial<Pick<QtDrawingItem, "points" | "rr" | "color" | "hidden" | "text">>): void;
  onQtSelect?(id: string | null): void;
  onDoubleClickEdit?(sel: NonNullable<Selection>): void;
  onEmptyClick?(): void;
}

const SVG = "http://www.w3.org/2000/svg";
const HIT = 24;
const DRAG_PX = 6;

function svg(tag: string, attrs: Record<string, string | number>, text?: string): SVGElement {
  const el = document.createElementNS(SVG, tag);
  for (const [k, v] of Object.entries(attrs)) el.setAttribute(k, String(v));
  if (text !== undefined) el.textContent = text;
  return el;
}

function isServerTool(t: Tool): t is Kind {
  return t === "level" || t === "trendline" || t === "box" || t === "note";
}

function isCursorTool(t: Tool): boolean {
  return t === "none" || t === "select";
}

function toolToJz(t: Tool): JzToolId {
  switch (t) {
    case "none":
    case "select":
      return "cursor";
    case "ruler":
      return "measure";
    case "level":
      return "hline";
    case "trendline":
      return "trend";
    case "box":
      return "rect";
    case "note":
      return "text";
    default:
      return t;
  }
}

function serverKindToJz(k: Kind): Exclude<JzToolId, "cursor"> {
  if (k === "level") return "hline";
  if (k === "trendline") return "trend";
  if (k === "box") return "rect";
  return "text";
}

function requiredPoints(t: Tool): number {
  if (isCursorTool(t)) return 0;
  if (t === "channel") return 3;
  if (t === "level" || t === "note" || t === "hray" || t === "vline") return 1;
  return 2;
}

export function drawingLabel(
  d: Pick<Drawing, "id" | "kind" | "points" | "text" | "author"> & { src?: string },
  bars: Pick<Bar, "time">[],
  latest = d.kind === "trendline" ? priceAtLatest(d.points, bars) : null,
): HTMLElement {
  let what = "";
  const p = d.points;
  if ((d.kind === "level" || d.kind === "note") && p[0]) what = fmtPrice(p[0].price);
  else if (d.kind === "box" && p.length === 2) what = `top ${fmtPrice(Math.max(p[0].price, p[1].price))}`;
  else if (d.kind === "trendline" && p.length === 2) {
    what = `latest ${fmtPrice(latest === null ? null : cents(latest))}`;
  }
  return h(
    "span",
    { class: `d-label${editable(d) ? "" : " other"}`, "data-id": d.id, "data-src": d.src || null },
    editable(d) ? null : h("span", { class: "d-author" }, authorLabel(d.author)),
    h("span", { class: "d-price" }, what),
    d.text ? h("span", { class: "d-text" }, d.text) : null,
  );
}

function tag(id: number, text: string, src: string): HTMLElement {
  return h("span", { class: "d-label small", "data-id": id, "data-src": src || null }, h("span", { class: "d-price" }, text));
}

interface At {
  index: number;
  time: string;
  utc: number;
  rawPrice: number;
  point: Point;
  qtPoint: QtDrawPoint;
  snapped: boolean;
  x: number;
  y: number;
}

interface ActiveDrag {
  sel: NonNullable<Selection>;
  handle: number | null;
  startX: number;
  startY: number;
  startIndex: number;
  startPrice: number;
  origServer?: Point[];
  curServer?: Point[];
  origQt?: QtDrawPoint[];
  curQt?: QtDrawPoint[];
  origRr?: number;
  curRr?: number;
  moved: boolean;
  fromWindow: boolean;
}

interface Pending {
  tool: Exclude<Tool, "none" | "select">;
  pts: At[];
  downX: number;
  downY: number;
}

export class DrawingLayer {
  readonly root: HTMLElement;
  private readonly svgEl: SVGSVGElement;
  private readonly labels: HTMLElement;
  private drawings: Drawing[] = [];
  private qtDrawings: QtDrawingItem[] = [];
  private overlays: Overlay[] = [];
  private selected: Selection = null;
  private tool: Tool = "none";
  private drag: ActiveDrag | null = null;
  private pending: Pending | null = null;
  private preview: At | null = null;
  private hover: At | null = null;
  private ruler: { a: At; b: At | null; done: boolean } | null = null;
  private emptyTap: { x: number; y: number } | null = null;
  private daily: Bar[];
  private rawBars: RawBarLike[] = [];
  private barUtcs: number[] = [];
  private aggregated = false;
  private readonly = false;
  private levelsOnly = false;
  private timeframe = TIMEFRAME;
  private barSecs = 86400;
  private canvasPrim: JzDrawingsPrimitive | null = null;
  snapOn = true;
  private frame = 0;
  private readonly resize: ResizeObserver | null = null;
  private readonly onRange = () => this.redraw();
  private readonly onScaleDrag = (e: PointerEvent) => {
    if (e.buttons) this.redraw();
  };
  private readonly onBoxDown = (e: PointerEvent) => this.handleBoxDown(e);
  private readonly onBoxMove = (e: PointerEvent) => this.handleBoxMove(e);
  private readonly onBoxUp = (e: PointerEvent) => this.handleBoxUp(e);
  private readonly onBoxDbl = (e: MouseEvent) => this.handleBoxDblClick(e);
  private readonly onWinMove = (e: PointerEvent) => {
    if (this.drag?.fromWindow) this.move(e);
  };
  private readonly onWinUp = (e: PointerEvent) => {
    if (this.drag?.fromWindow) this.up(e);
  };
  private readonly onKey = (e: KeyboardEvent) => {
    if (e.key === "Escape" && (this.ruler || this.pending)) {
      this.ruler = null;
      this.pending = null;
      this.preview = null;
      this.redraw();
    }
  };

  constructor(
    private readonly box: HTMLElement,
    private readonly chart: IChartApi,
    private series: ISeriesApi<SeriesType>,
    private bars: Bar[],
    private readonly hooks: LayerHooks,
  ) {
    this.daily = bars;
    this.rebuildUtcs();
    this.svgEl = svg("svg", { class: "draw-svg", "aria-hidden": "true" }) as SVGSVGElement;
    this.labels = h("div", { class: "draw-labels" });
    this.root = h("div", { class: "draw-layer" });
    this.root.append(this.svgEl, this.labels);
    box.appendChild(this.root);

    this.attachPrimitive();

    this.root.addEventListener("pointerdown", (e) => this.down(e));
    this.root.addEventListener("pointermove", (e) => this.move(e));
    this.root.addEventListener("pointerup", (e) => this.up(e));
    this.root.addEventListener("pointercancel", () => this.cancel());
    this.root.addEventListener("pointerleave", () => {
      if (!this.drag && !this.pending) this.setHover(null);
    });
    this.labels.addEventListener("click", (e) => {
      if (!isCursorTool(this.tool)) return;
      const t = (e.target as HTMLElement | null)?.closest?.("[data-id]") as HTMLElement | null;
      if (t && t.dataset.id) this.hooks.onSelect(Number(t.dataset.id));
    });

    box.addEventListener("pointerdown", this.onBoxDown, true);
    box.addEventListener("pointermove", this.onBoxMove, true);
    box.addEventListener("pointerup", this.onBoxUp, true);
    box.addEventListener("dblclick", this.onBoxDbl, true);
    box.addEventListener("wheel", this.onRange, { passive: true });
    box.addEventListener("pointerup", this.onRange);
    box.addEventListener("pointermove", this.onScaleDrag);
    if (typeof window !== "undefined") {
      window.addEventListener("pointermove", this.onWinMove);
      window.addEventListener("pointerup", this.onWinUp);
    }
    chart.timeScale().subscribeVisibleLogicalRangeChange(this.onRange);
    if (typeof ResizeObserver !== "undefined") {
      this.resize = new ResizeObserver(() => this.redraw());
      this.resize.observe(box);
    }
    document.addEventListener("keydown", this.onKey);
  }

  private coordContext(): DrawingCoordContext {
    return {
      timeToX: (utc) => this.xOfUtc(utc),
      priceToY: (p) => this.yOf(p),
      logicalOf: (utc) => logicalOfUtc(this.barUtcs, utc, this.barSecs),
      formatPrice: (p) => formatDrawPrice(p),
    };
  }

  private attachPrimitive() {
    if (typeof (this.series as any)?.attachPrimitive !== "function") {
      this.canvasPrim = null;
      return;
    }
    const prim = new JzDrawingsPrimitive(this.coordContext());
    (this.series as any).attachPrimitive(prim);
    this.canvasPrim = prim;
  }

  private detachPrimitive() {
    if (this.canvasPrim && typeof (this.series as any)?.detachPrimitive === "function") {
      try {
        (this.series as any).detachPrimitive(this.canvasPrim);
      } catch {
      }
    }
    this.canvasPrim = null;
  }

  private rebuildUtcs() {
    if (this.rawBars.length === this.bars.length && this.rawBars.length > 0) {
      this.barUtcs = this.rawBars.map((b) => barTimeToUtc(b));
    } else {
      this.barUtcs = this.bars.map((b) => barTimeToUtc(b));
    }
  }

  setFrame(f: Frame) {
    const nextTf = f.timeframe ?? TIMEFRAME;
    const seriesChanged = f.series !== this.series;
    if (seriesChanged || nextTf !== this.timeframe || f.readonly !== this.readonly || f.aggregated !== this.aggregated) {
      this.drag = null;
      this.pending = null;
      this.preview = null;
      this.ruler = null;
    }
    if (seriesChanged) {
      this.detachPrimitive();
      this.series = f.series;
      this.attachPrimitive();
    }
    this.aggregated = f.aggregated;
    this.readonly = f.readonly;
    this.levelsOnly = f.levelsOnly === true;
    this.timeframe = nextTf;
    this.barSecs = f.barSecs ?? (nextTf === INTRA_TIMEFRAME ? 60 : 86400);
    this.rawBars = f.rawBars ?? [];
    this.syncBars(f.bars, f.daily, f.rawBars);
  }

  syncBars(bars: Bar[], daily: Bar[], rawBars?: RawBarLike[]) {
    this.bars = bars;
    this.daily = daily;
    if (rawBars) this.rawBars = rawBars;
    else if (this.rawBars.length !== bars.length) this.rawBars = [];
    this.rebuildUtcs();
    this.redraw();
  }

  dispose() {
    this.detachPrimitive();
    this.setChartInteractive(true);
    this.chart.timeScale().unsubscribeVisibleLogicalRangeChange(this.onRange);
    this.resize?.disconnect();
    this.box.removeEventListener("pointerdown", this.onBoxDown, true);
    this.box.removeEventListener("pointermove", this.onBoxMove, true);
    this.box.removeEventListener("pointerup", this.onBoxUp, true);
    this.box.removeEventListener("dblclick", this.onBoxDbl, true);
    this.box.removeEventListener("wheel", this.onRange);
    this.box.removeEventListener("pointerup", this.onRange);
    this.box.removeEventListener("pointermove", this.onScaleDrag);
    if (typeof window !== "undefined") {
      window.removeEventListener("pointermove", this.onWinMove);
      window.removeEventListener("pointerup", this.onWinUp);
    }
    if (typeof document !== "undefined") document.removeEventListener("keydown", this.onKey);
    if (this.frame && typeof cancelAnimationFrame !== "undefined") cancelAnimationFrame(this.frame);
    this.root.remove();
  }

  setData(drawings: Drawing[], overlays: Overlay[], selected: number | Selection | null, qtDrawings?: QtDrawingItem[]) {
    this.drawings = drawings;
    this.overlays = overlays;
    if (qtDrawings !== undefined) this.qtDrawings = qtDrawings;
    if (typeof selected === "number") this.selected = { kind: "server", id: selected };
    else this.selected = selected;
    this.redraw();
  }

  private setChartInteractive(on: boolean) {
    if (typeof (this.chart as any)?.applyOptions === "function") {
      (this.chart as any).applyOptions({ handleScroll: on, handleScale: on });
    }
  }

  setTool(t: Tool) {
    this.tool = t;
    this.pending = null;
    this.preview = null;
    this.drag = null;
    this.hover = null;
    if (!(isCursorTool(t) && this.ruler?.done)) this.ruler = null;
    this.emptyTap = null;
    const active = t !== "none";
    const cursorMode = isCursorTool(t);
    this.root.classList.toggle("active", active);
    this.root.dataset.tool = t;
    this.setChartInteractive(cursorMode);
    if (cursorMode) this.box.style.cursor = "";
    this.redraw();
  }

  redraw() {
    if (this.frame) return;
    const run = () => {
      this.frame = 0;
      this.render();
    };
    if (typeof requestAnimationFrame === "undefined") run();
    else this.frame = requestAnimationFrame(run);
  }

  private xOfIndex(i: number): number | null {
    return this.chart.timeScale().logicalToCoordinate(i as Logical);
  }

  private xOfUtc(utc: number): number | null {
    const l = logicalOfUtc(this.barUtcs, utc, this.barSecs);
    return l === null ? null : this.chart.timeScale().logicalToCoordinate(l as Logical);
  }

  private locate(t: string): number {
    return this.timeframe === INTRA_TIMEFRAME || this.aggregated ? holdingIndex(this.bars, t) : indexOfDate(this.bars, t);
  }

  private utcOfServerTime(t: string): number {
    const i = this.locate(t);
    if (i >= 0 && i < this.barUtcs.length && Number.isFinite(this.barUtcs[i])) return this.barUtcs[i];
    const early = this.secsBefore(t);
    return early !== null && Number.isFinite(this.barUtcs[0]) ? this.barUtcs[0] - early : barTimeToUtc({ time: t });
  }

  /** Whether a candle of one or more hours that holds the first bar starts then: a line begun on it stays on smaller bars. */
  private startsHours(ms: number): boolean {
    const first = timeMs(this.bars[0].time);
    return HOURS.some((s) => ms === first - (first % (SIZE_SECS[s as IntraSize] * 1000)));
  }

  /** How long before the first bar a time is, when under an hour: the start of the hour that bar is in; or the start of a longer candle it is in. Else null. */
  private secsBefore(t: string): number | null {
    if (this.timeframe !== INTRA_TIMEFRAME || !this.bars.length) return null;
    const s = (timeMs(this.bars[0].time) - timeMs(t)) / 1000;
    return s > 0 && (s < 3600 || this.startsHours(timeMs(t))) ? s : null;
  }

  /** A time's place among the bars: a point just before the first one lies left of it, by its own time. */
  private placeOf(t: string): number {
    const early = this.secsBefore(t);
    return early !== null ? -early / this.barSecs : this.locate(t);
  }

  private lineAt(points: Point[], index: number): number | null {
    if (points.length !== 2 || !this.bars.length) return null;
    const i1 = this.placeOf(points[0].time);
    const i2 = this.placeOf(points[1].time);
    if (i1 === i2) return points[1].price;
    return points[0].price + ((points[1].price - points[0].price) * (index - i1)) / (i2 - i1);
  }

  private xOfTime(t: string): number | null {
    const i = this.placeOf(t);
    return i === -1 && this.secsBefore(t) === null ? null : this.xOfIndex(i);
  }

  private yOf(p: number): number | null {
    return this.series.priceToCoordinate(p);
  }

  private plotBounds() {
    const panes = typeof this.chart.panes === "function" ? this.chart.panes() : [];
    const hPx = panes.length > 0 && typeof panes[0].getHeight === "function" ? panes[0].getHeight() : this.root.clientHeight || Infinity;
    const wPx = this.chart.timeScale().width() || this.root.clientWidth || Infinity;
    return { wPx, hPx };
  }

  private inPlot(e: { clientX: number; clientY: number }): boolean {
    const r = this.box.getBoundingClientRect();
    if (r.width === 0 && r.height === 0) return true;
    const x = e.clientX - r.left;
    const y = e.clientY - r.top;
    const { wPx, hPx } = this.plotBounds();
    return x >= 0 && x <= wPx && y >= 0 && y <= hPx;
  }

  private isIgnoredUiTarget(tgt: EventTarget | null): boolean {
    const el = tgt as Element | null;
    return Boolean(el?.closest?.(".jz-sel-bar, .jz-note-pop, .cv-news-pin, .cv-news-pop, .cv-mark, .ov-label"));
  }

  private at(
    e: { clientX: number; clientY: number; shiftKey?: boolean; ctrlKey?: boolean; metaKey?: boolean },
    anchor?: { x: number; y: number; time: string; utc: number; price: number } | null,
  ): At | null {
    if (!this.bars.length) return null;
    const r = this.root.getBoundingClientRect();
    let x = e.clientX - r.left;
    let y = e.clientY - r.top;
    let forcedAxis: "h" | "v" | null = null;
    if (e.shiftKey && anchor) {
      const c = constrain45({ x: anchor.x, y: anchor.y }, { x, y });
      x = c.x;
      y = c.y;
      forcedAxis = c.axis;
    }
    const logical = this.chart.timeScale().coordinateToLogical(x);
    const raw = this.series.coordinateToPrice(y);
    if (logical === null || raw === null || !Number.isFinite(raw)) return null;
    const index = Math.max(0, Math.min(this.bars.length - 1, Math.round(logical)));
    const bar = this.bars[index];
    let snapped = false;
    let priceVal = cents(raw);
    let utc = utcOfLogical(this.barUtcs, Number(logical), this.barSecs) ?? this.barUtcs[index] ?? barTimeToUtc(bar);
    let timeStr = bar.time;

    if (e.ctrlKey || e.metaKey) {
      priceVal = snapToOHLC(bar, raw);
      utc = this.barUtcs[index] ?? utc;
      snapped = true;
    } else if (this.snapOn) {
      const s = snap(raw, y, bar, (p) => this.yOf(p));
      priceVal = s.price;
      snapped = s.snapped !== null;
    }
    if (forcedAxis === "h" && anchor) {
      priceVal = anchor.price;
    }
    if (forcedAxis === "v" && anchor) {
      utc = anchor.utc;
      timeStr = anchor.time;
    }
    const pricePt = priceVal > 0 ? priceVal : 0.01;
    return {
      index,
      time: timeStr,
      utc,
      rawPrice: raw,
      point: { time: timeStr, price: pricePt },
      qtPoint: { time: Math.round(utc), price: pricePt },
      snapped,
      x,
      y,
    };
  }

  private setHover(a: At | null) {
    this.hover = a;
    this.redraw();
  }

  private serverVisible(d0: Drawing): boolean {
    if (this.levelsOnly && d0.kind !== "level") return false;
    if (this.timeframe === INTRA_TIMEFRAME && d0.kind !== "level") {
      if (d0.timeframe === TIMEFRAME) return false;
      if (d0.timeframe === INTRA_TIMEFRAME && this.bars.length) {
        // From the start of its hour: a line begun on an hour's candle stays on the smaller bars of that hour.
        const firstMs = Math.floor(timeMs(this.bars[0].time) / 3600_000) * 3600_000;
        const before = (ms: number) => ms < firstMs && !this.startsHours(ms);
        const lastMs = timeMs(this.bars[this.bars.length - 1].time) + this.barSecs * 1000;
        const times = d0.points.map((p) => timeMs(p.time));
        if (d0.kind === "trendline") {
          if (before(Math.min(...times)) || Math.max(...times) >= lastMs) return false;
        } else if (before(Math.max(...times)) || Math.min(...times) >= lastMs) return false;
      }
    }
    return true;
  }

  private toRenderableServer(d0: Drawing): RenderableDrawing {
    const pts = (this.drag?.sel.kind === "server" && this.drag.sel.id === d0.id && this.drag.curServer) || d0.points;
    const isSel = this.selected?.kind === "server" && this.selected.id === d0.id;
    return {
      key: `s:${d0.id}`,
      type: serverKindToJz(d0.kind),
      points: pts.map((p) => ({
        time: this.utcOfServerTime(p.time),
        price: p.price,
      })),
      text: d0.text,
      author: d0.author,
      selected: isSel,
    };
  }

  private toRenderableQt(q: QtDrawingItem): RenderableDrawing {
    const active = this.drag?.sel.kind === "qt" && this.drag.sel.id === q.id;
    const pts = (active && this.drag?.curQt) || q.points;
    const rr = active && this.drag?.curRr !== undefined ? this.drag.curRr : q.rr;
    const isSel = this.selected?.kind === "qt" && this.selected.id === q.id;
    return {
      key: `q:${q.id}`,
      type: q.type,
      points: pts,
      color: q.color,
      rr,
      text: q.text,
      author: "jeszie",
      selected: isSel,
    };
  }

  private allRenderables(): RenderableDrawing[] {
    const out: RenderableDrawing[] = [];
    for (const d0 of this.drawings) {
      if (!this.serverVisible(d0)) continue;
      out.push(this.toRenderableServer(d0));
    }
    for (const q of this.qtDrawings) {
      if (q.hidden) continue;
      out.push(this.toRenderableQt(q));
    }
    return out;
  }

  private lookupSelection(x: number, y: number): { sel: NonNullable<Selection>; handle: number | null; rd: RenderableDrawing } | null {
    const coord = this.coordContext();
    const list = this.allRenderables();

    if (this.selected) {
      const selKey = this.selected.kind === "server" ? `s:${this.selected.id}` : `q:${this.selected.id}`;
      const selRd = list.find((item) => item.key === selKey);
      if (selRd) {
        const hd = handleAtDrawing(selRd, x, y, coord);
        if (hd >= 0) return { sel: this.selected, handle: hd, rd: selRd };
      }
    }

    const hit = hitTestDrawing(list, x, y, coord);
    if (!hit) return null;
    const sel: NonNullable<Selection> = hit.key.startsWith("s:")
      ? { kind: "server", id: Number(hit.key.slice(2)) }
      : { kind: "qt", id: hit.key.slice(2) };
    const hd = handleAtDrawing(hit, x, y, coord);
    return { sel, handle: hd >= 0 ? hd : null, rd: hit };
  }

  private handleBoxDown(e: PointerEvent) {
    if (!isCursorTool(this.tool)) return;
    if (e.button !== undefined && e.button > 0) return;
    if (this.isIgnoredUiTarget(e.target)) return;
    if (!this.inPlot(e)) return;
    const r = this.root.getBoundingClientRect();
    const x = e.clientX - r.left;
    const y = e.clientY - r.top;
    const found = this.lookupSelection(x, y);
    if (!found) {
      this.emptyTap = { x: e.clientX, y: e.clientY };
      return;
    }
    const a = this.at(e);
    if (!a) return;

    if (found.sel.kind === "server") {
      const d = findById(this.drawings, found.sel.id);
      if (!d) return;
      e.stopPropagation();
      e.preventDefault();
      this.hooks.onSelect(d.id);
      if (!editable(d) || this.readonly) return;
      this.drag = {
        sel: found.sel,
        handle: found.handle,
        startX: a.x,
        startY: a.y,
        startIndex: a.index,
        startPrice: a.rawPrice,
        origServer: d.points.map((p) => ({ ...p })),
        curServer: d.points.map((p) => ({ ...p })),
        moved: false,
        fromWindow: true,
      };
      this.setChartInteractive(false);
    } else {
      const q = this.qtDrawings.find((it) => it.id === found.sel.id);
      if (!q) return;
      e.stopPropagation();
      e.preventDefault();
      this.hooks.onQtSelect?.(q.id);
      this.drag = {
        sel: found.sel,
        handle: found.handle,
        startX: a.x,
        startY: a.y,
        startIndex: a.index,
        startPrice: a.rawPrice,
        origQt: q.points.map((p) => ({ ...p })),
        curQt: q.points.map((p) => ({ ...p })),
        origRr: q.rr ?? 2,
        curRr: q.rr ?? 2,
        moved: false,
        fromWindow: true,
      };
      this.setChartInteractive(false);
    }
  }

  private handleBoxMove(e: PointerEvent) {
    if (!isCursorTool(this.tool) || this.drag) return;
    if (this.isIgnoredUiTarget(e.target) || !this.inPlot(e)) {
      this.box.style.cursor = "";
      return;
    }
    const r = this.root.getBoundingClientRect();
    const found = this.lookupSelection(e.clientX - r.left, e.clientY - r.top);
    if (!found) this.box.style.cursor = "";
    else if (found.handle !== null) this.box.style.cursor = "pointer";
    else this.box.style.cursor = "grab";
  }

  private handleBoxUp(e: PointerEvent) {
    if (!this.emptyTap) return;
    const d = Math.hypot(e.clientX - this.emptyTap.x, e.clientY - this.emptyTap.y);
    this.emptyTap = null;
    if (d < DRAG_PX && isCursorTool(this.tool) && !this.isIgnoredUiTarget(e.target)) {
      this.hooks.onEmptyClick?.();
    }
  }

  private handleBoxDblClick(e: MouseEvent) {
    if (!isCursorTool(this.tool) || this.isIgnoredUiTarget(e.target) || !this.inPlot(e)) return;
    const r = this.root.getBoundingClientRect();
    const found = this.lookupSelection(e.clientX - r.left, e.clientY - r.top);
    if (!found) return;
    if (found.sel.kind === "server") {
      const d = findById(this.drawings, found.sel.id);
      if (d && editable(d) && !this.readonly) {
        e.stopPropagation();
        this.hooks.onDoubleClickEdit?.(found.sel);
      }
    } else {
      const q = this.qtDrawings.find((it) => it.id === found.sel.id);
      if (q) {
        e.stopPropagation();
        this.hooks.onDoubleClickEdit?.(found.sel);
      }
    }
  }

  private down(e: PointerEvent) {
    if (e.button !== undefined && e.button > 0) return;
    if (this.isIgnoredUiTarget(e.target)) return;

    if (this.tool === "select" || this.tool === "none") {
      const t = (e.target as Element | null)?.closest?.("[data-id]") as HTMLElement | SVGElement | null;
      const id = t?.getAttribute("data-id");
      if (!id) {
        if (this.tool === "select") this.hooks.onSelect(null);
        return;
      }
      const a = this.at(e);
      if (!a) return;
      const d = findById(this.drawings, Number(id));
      if (!d) return;
      e.preventDefault();
      try {
        this.root.setPointerCapture(e.pointerId);
      } catch {
      }
      this.hooks.onSelect(d.id);
      if (!editable(d) || this.readonly) return;
      const hd = t?.getAttribute("data-handle");
      this.drag = {
        sel: { kind: "server", id: d.id },
        handle: hd === null || hd === undefined ? null : Number(hd),
        startIndex: a.index,
        startPrice: a.rawPrice,
        startX: a.x,
        startY: a.y,
        origServer: d.points.map((p) => ({ ...p })),
        curServer: d.points.map((p) => ({ ...p })),
        moved: false,
        fromWindow: false,
      };
      return;
    }

    const activeTool = this.tool;
    if (isServerTool(activeTool) && this.readonly) return;
    const anchorAt = this.pending?.pts[this.pending.pts.length - 1];
    const a = this.at(e, anchorAt ? { x: anchorAt.x, y: anchorAt.y, time: anchorAt.time, utc: anchorAt.utc, price: anchorAt.point.price } : null);
    if (!a) return;
    e.preventDefault();
    e.stopPropagation();
    try {
      this.root.setPointerCapture(e.pointerId);
    } catch {
    }

    const need = requiredPoints(activeTool);
    if (need === 1) {
      this.commitTool(activeTool, [a]);
      return;
    }

    if (this.pending && this.pending.tool === activeTool) {
      this.pending.pts.push(a);
      this.pending.downX = a.x;
      this.pending.downY = a.y;
      if (this.pending.pts.length >= need) {
        const done = this.pending.pts.slice(0, need);
        this.pending = null;
        this.preview = null;
        this.commitTool(activeTool, done);
        this.redraw();
        return;
      }
      this.preview = a;
      this.setHover(a);
      return;
    }

    this.pending = { tool: activeTool, pts: [a], downX: a.x, downY: a.y };
    this.preview = a;
    if (activeTool === "ruler" || activeTool === "measure") {
      this.ruler = { a, b: null, done: false };
    }
    this.setHover(a);
  }

  private commitTool(activeTool: Exclude<Tool, "none" | "select">, pts: At[]) {
    if (isServerTool(activeTool)) {
      this.hooks.onDraft(
        { kind: activeTool, points: pts.map((p) => p.point), text: "" },
        { x: pts[0].x, y: pts[0].y },
      );
      return;
    }
    const extType: JzExtKind = activeTool === "ruler" ? "measure" : (activeTool as JzExtKind);
    if (extType === "measure" && pts.length >= 2) {
      this.ruler = { a: pts[0], b: pts[1], done: true };
    }
    this.hooks.onQtCreate?.({
      type: extType,
      points: pts.map((p) => p.qtPoint),
      rr: extType === "long" || extType === "short" ? 2 : undefined,
    });
  }

  private move(e: PointerEvent) {
    if (this.drag) {
      const g = this.drag;
      const anchor =
        g.handle !== null && g.origQt && g.origQt.length >= 2
          ? (() => {
              const otherIdx = g.handle === 0 ? 1 : 0;
              const op = g.origQt![otherIdx];
              const ox = this.xOfUtc(op.time);
              const oy = this.yOf(op.price);
              return ox !== null && oy !== null ? { x: ox, y: oy, time: "", utc: op.time, price: op.price } : null;
            })()
          : null;
      const a = this.at(e, anchor);
      if (!a) return;
      if (Math.hypot(a.x - g.startX, a.y - g.startY) >= DRAG_PX) g.moved = true;
      if (!g.moved) return;

      if (g.sel.kind === "server" && g.origServer) {
        const d = findById(this.drawings, g.sel.id);
        if (!d) return;
        if (pointCount(d.kind) === 1 || g.handle !== null) {
          const which = g.handle ?? 0;
          g.curServer = g.origServer.map((p, i) => {
            if (i !== which) return { ...p };
            if (d.kind === "level" && d.timeframe !== this.timeframe) return { time: p.time, price: a.point.price };
            return { ...a.point };
          });
        } else {
          const di = a.index - g.startIndex;
          const dp = a.rawPrice - g.startPrice;
          g.curServer = g.origServer.map((p) => {
            const i = Math.max(0, Math.min(this.bars.length - 1, this.locate(p.time) + di));
            return { time: di === 0 ? p.time : this.bars[i].time, price: Math.max(0.01, cents(p.price + dp)) };
          });
        }
        this.setHover(a);
        return;
      }

      if (g.sel.kind === "qt" && g.origQt) {
        const q = this.qtDrawings.find((it) => it.id === g.sel.id);
        if (!q) return;
        if (g.handle === 2 && (q.type === "long" || q.type === "short") && g.origQt.length >= 2) {
          const { risk } = longShortLevels({ type: q.type, points: g.origQt, rr: g.origRr });
          const entry = g.origQt[0].price;
          const nextRr = Math.max(0.2, Math.min(20, Math.abs(a.qtPoint.price - entry) / risk));
          g.curRr = Math.round(nextRr * 100) / 100;
          this.setHover(a);
          return;
        }
        if (g.origQt.length === 1 || g.handle !== null) {
          const which = g.handle ?? 0;
          g.curQt = g.origQt.map((p, i) => (i === which ? { ...a.qtPoint } : { ...p }));
        } else {
          const dx = a.x - g.startX;
          const dy = a.y - g.startY;
          const ts = this.chart.timeScale();
          g.curQt = g.origQt.map((p) => {
            const ox = this.xOfUtc(p.time);
            const oy = this.yOf(p.price);
            if (ox === null || oy === null) return { ...p };
            const nLog = ts.coordinateToLogical(ox + dx);
            const nUtc = nLog === null ? p.time : utcOfLogical(this.barUtcs, Number(nLog), this.barSecs) ?? p.time;
            const nPx = this.series.coordinateToPrice(oy + dy);
            return { time: Math.round(nUtc), price: nPx !== null && Number.isFinite(nPx) && nPx > 0 ? nPx : p.price };
          });
        }
        this.setHover(a);
      }
      return;
    }

    if (isCursorTool(this.tool)) return;

    const anchorAt = this.pending?.pts[this.pending.pts.length - 1];
    const a = this.at(e, anchorAt ? { x: anchorAt.x, y: anchorAt.y, time: anchorAt.time, utc: anchorAt.utc, price: anchorAt.point.price } : null);
    if (!a) return;
    if (this.pending) {
      this.preview = a;
      if ((this.pending.tool === "ruler" || this.pending.tool === "measure") && this.ruler && !this.ruler.done) {
        this.ruler.b = a;
      }
    }
    this.setHover(a);
  }

  private up(e: PointerEvent) {
    if (this.drag) {
      const g = this.drag;
      this.drag = null;
      this.hover = null;
      if (g.fromWindow && isCursorTool(this.tool)) this.setChartInteractive(true);
      if (g.moved) {
        if (g.sel.kind === "server" && g.curServer) {
          this.hooks.onMove(g.sel.id, g.curServer);
        } else if (g.sel.kind === "qt") {
          const patch: Partial<Pick<QtDrawingItem, "points" | "rr">> = {};
          if (g.curQt) patch.points = g.curQt;
          if (g.curRr !== undefined && g.curRr !== g.origRr) patch.rr = g.curRr;
          if (patch.points || patch.rr !== undefined) this.hooks.onQtUpdate?.(g.sel.id, patch);
        }
      }
      this.redraw();
      return;
    }

    if (this.pending) {
      const activeTool = this.pending.tool;
      const anchorAt = this.pending.pts[this.pending.pts.length - 1];
      const a = this.at(e, { x: anchorAt.x, y: anchorAt.y, time: anchorAt.time, utc: anchorAt.utc, price: anchorAt.point.price });
      if (!a) return;
      const moved = Math.hypot(a.x - this.pending.downX, a.y - this.pending.downY) >= DRAG_PX;
      if (!moved) return;
      const need = requiredPoints(activeTool);
      if (this.pending.pts.length === 1 && need === 2) {
        const first = this.pending.pts[0];
        this.pending = null;
        this.preview = null;
        this.commitTool(activeTool, [first, a]);
        this.redraw();
      } else if (this.pending.pts.length === 1 && need === 3) {
        this.pending.pts.push(a);
        this.preview = a;
        this.redraw();
      }
    }
  }

  private cancel() {
    if (this.drag?.fromWindow && isCursorTool(this.tool)) this.setChartInteractive(true);
    this.drag = null;
    this.pending = null;
    this.preview = null;
    this.hover = null;
    this.redraw();
  }

  private buildTempRenderable(): RenderableDrawing | null {
    if (!this.pending || !this.preview) return null;
    const t = toolToJz(this.pending.tool);
    if (t === "cursor") return null;
    const pts = [...this.pending.pts, this.preview];
    return {
      key: "_draft",
      type: t,
      points: pts.map((p) => p.qtPoint),
      rr: t === "long" || t === "short" ? 2 : undefined,
      draft: true,
    };
  }

  private render() {
    const panes = typeof this.chart.panes === "function" ? this.chart.panes() : [];
    const top = panes.length > 1 ? panes[0].getHeight() : 0;
    this.root.style.height = top > 0 ? `${top}px` : "";
    this.root.style.bottom = top > 0 ? "auto" : "";
    const w = this.root.clientWidth;
    const ht = this.root.clientHeight;
    const pane = this.chart.timeScale().width() || w;
    this.svgEl.setAttribute("width", String(w));
    this.svgEl.setAttribute("height", String(ht));
    this.svgEl.replaceChildren();
    this.labels.replaceChildren();

    const place = (el: HTMLElement, x: number, y: number, cls = "") => {
      if (cls !== "left" && x > pane - 120) {
        cls = "right";
        x = Math.min(x, pane - 4);
      }
      const cy = ht > 0 ? Math.min(Math.max(y, 10), Math.max(10, ht - 18)) : Math.max(y, 0);
      el.style.left = `${Math.round(Math.min(Math.max(x, 0), pane))}px`;
      el.style.top = `${Math.round(cy)}px`;
      if (cls && cls !== "left") el.classList.add(cls);
      this.labels.appendChild(el);
    };

    const overlays =
      this.levelsOnly || this.timeframe === INTRA_TIMEFRAME
        ? this.overlays.filter((o) => o.kind === "level")
        : this.aggregated
          ? this.overlays.map((o) => (o.kind === "line" ? { ...o, points: overlayOnBars(o.points ?? [], this.bars) } : o))
          : this.overlays;
    for (const o of overlays) this.renderOverlay(o, pane, place);

    const temp = this.buildTempRenderable();
    let snapPt: { x: number; y: number } | null = null;
    if (this.hover && this.hover.snapped) {
      const sx = this.xOfIndex(this.hover.index);
      const sy = this.yOf(this.hover.point.price);
      if (sx !== null && sy !== null) snapPt = { x: sx, y: sy };
    }

    if (this.canvasPrim) {
      this.canvasPrim.setState(this.allRenderables(), temp, snapPt);
      return;
    }

    // SVG fallback (jsdom / headless environments without attachPrimitive)
    for (const d0 of this.drawings) {
      if (!this.serverVisible(d0)) continue;
      const d =
        this.drag?.sel.kind === "server" && this.drag.sel.id === d0.id && this.drag.curServer
          ? { ...d0, points: this.drag.curServer }
          : d0;
      this.renderDrawingSvg(d, pane, place);
    }

    for (const q0 of this.qtDrawings) {
      if (q0.hidden) continue;
      this.renderQtSvg(this.toRenderableQt(q0), pane, ht);
    }

    if (this.pending && this.preview) {
      if (isServerTool(this.pending.tool)) {
        const fake = {
          id: -1,
          kind: this.pending.tool,
          points: [this.pending.pts[0].point, this.preview.point],
          text: "",
          author: "jeszie",
        } as Drawing;
        this.renderShapeSvg(fake, pane, true);
      } else if (temp) {
        this.renderQtSvg(temp, pane, ht);
      }
    }

    if (snapPt) this.svgEl.appendChild(svg("circle", { cx: snapPt.x, cy: snapPt.y, r: 5, class: "snap" }));
    if (this.ruler && this.ruler.b) this.renderRuler(this.ruler.a, this.ruler.b, place);
  }

  private renderQtSvg(d: RenderableDrawing, W: number, H: number) {
    const pts = d.points.map((p) => ({
      ...p,
      x: this.xOfUtc(p.time),
      y: this.yOf(p.price),
    }));
    if (pts.some((p) => p.x === null || p.y === null)) return;
    const a = { ...pts[0], x: pts[0].x!, y: pts[0].y! };
    const b = pts[1] ? { ...pts[1], x: pts[1].x!, y: pts[1].y! } : null;
    const c = pts[2] ? { ...pts[2], x: pts[2].x!, y: pts[2].y! } : null;
    const col = d.color || "#2962ff";
    const sw = d.selected ? 2.2 : 1.5;
    const g = svg("g", { "data-qtid": d.key.slice(2), ...(d.draft ? { class: "preview" } : {}) });
    const far = (both: boolean) => {
      if (!b) return [a.x, a.y, a.x, a.y];
      const dx = b.x - a.x;
      const dy = b.y - a.y;
      const len = Math.hypot(dx, dy) || 1;
      const x2 = a.x + (dx / len) * 1e4;
      const y2 = a.y + (dy / len) * 1e4;
      return [both ? a.x - (dx / len) * 1e4 : a.x, both ? a.y - (dy / len) * 1e4 : a.y, x2, y2];
    };
    switch (d.type) {
      case "ray":
      case "extended": {
        const [x1, y1, x2, y2] = far(d.type === "extended");
        g.append(svg("line", { x1, y1, x2, y2, stroke: col, "stroke-width": sw }));
        break;
      }
      case "hray":
        g.append(svg("line", { x1: a.x, y1: a.y, x2: W, y2: a.y, stroke: col, "stroke-width": sw }));
        break;
      case "vline":
        g.append(svg("line", { x1: a.x, y1: 0, x2: a.x, y2: H, stroke: col, "stroke-width": sw }));
        break;
      case "channel":
        if (b) {
          g.append(svg("line", { x1: a.x, y1: a.y, x2: b.x, y2: b.y, stroke: col, "stroke-width": sw }));
          if (c) {
            const off = c.y - (a.y + ((b.y - a.y) * (c.x - a.x)) / (b.x - a.x || 1));
            g.append(svg("line", { x1: a.x, y1: a.y + off, x2: b.x, y2: b.y + off, stroke: col, "stroke-width": sw }));
          }
        }
        break;
      case "fib":
        if (b) {
          const x1 = Math.min(a.x, b.x);
          const x2 = Math.max(a.x, b.x);
          for (const lv of FIB_LEVELS) {
            const p = b.price + (a.price - b.price) * lv;
            const y = this.yOf(p);
            if (y !== null) g.append(svg("line", { x1, y1: y, x2, y2: y, stroke: d.color || "#787b86", "stroke-width": 1.2 }));
          }
        }
        break;
      case "measure":
        if (b) {
          const up = b.price >= a.price;
          g.append(
            svg("rect", {
              x: Math.min(a.x, b.x),
              y: Math.min(a.y, b.y),
              width: Math.max(1, Math.abs(b.x - a.x)),
              height: Math.max(1, Math.abs(b.y - a.y)),
              fill: up ? "#089981" : "#f23645",
              "fill-opacity": 0.16,
            }),
          );
        }
        break;
      case "long":
      case "short":
        if (b) {
          const { stop, target } = longShortLevels(d);
          const ys = this.yOf(stop);
          const yt = this.yOf(target);
          if (ys === null || yt === null) break;
          const x1 = Math.min(a.x, b.x);
          const rw = Math.max(Math.abs(b.x - a.x), 40);
          g.append(svg("rect", { x: x1, y: Math.min(a.y, yt), width: rw, height: Math.max(1, Math.abs(yt - a.y)), fill: "#089981", "fill-opacity": 0.2 }));
          g.append(svg("rect", { x: x1, y: Math.min(a.y, ys), width: rw, height: Math.max(1, Math.abs(ys - a.y)), fill: "#f23645", "fill-opacity": 0.2 }));
          g.append(svg("line", { x1, y1: a.y, x2: x1 + rw, y2: a.y, stroke: "#9598a1", "stroke-width": 1.2 }));
        }
        break;
    }
    this.svgEl.append(g);
  }

  private renderRuler(a: At, b: At, place: (el: HTMLElement, x: number, y: number, cls?: string) => void) {
    const p = { x: this.xOfIndex(a.index), y: this.yOf(a.point.price) };
    const q = { x: this.xOfIndex(b.index), y: this.yOf(b.point.price) };
    if (p.x === null || p.y === null || q.x === null || q.y === null) return;
    this.svgEl.appendChild(svg("line", { x1: p.x, y1: p.y, x2: q.x, y2: q.y, class: "ruler" }));
    const m = measure({ index: a.index, time: a.time, price: a.point.price }, { index: b.index, time: b.time, price: b.point.price });
    place(h("span", { class: `d-label ruler-label ${m.change > 0 ? "up" : m.change < 0 ? "down" : ""}` }, measureWords(m)), q.x + 6, q.y);
  }

  private renderOverlay(o: Overlay, pane: number, place: (el: HTMLElement, x: number, y: number, cls?: string) => void) {
    const label = num(o.name, o.src, "ov-label");
    if (o.kind === "level") {
      if (typeof o.price !== "number") return;
      const y = this.yOf(o.price);
      if (y === null) return;
      this.svgEl.appendChild(svg("line", { x1: 0, y1: y, x2: pane, y2: y, class: "overlay" }));
      place(label, 4, y, "left");
      return;
    }
    const byTime = new Map(this.bars.map((b, i) => [b.time, i]));
    const pts: string[] = [];
    let last: [number, number] | null = null;
    for (const p of o.points ?? []) {
      const i = byTime.get(p.time);
      if (i === undefined || typeof p.value !== "number") continue;
      const x = this.xOfIndex(i);
      const y = this.yOf(p.value);
      if (x === null || y === null) continue;
      pts.push(`${x},${y}`);
      last = [x, y];
    }
    if (pts.length < 2 || !last) return;
    this.svgEl.appendChild(svg("polyline", { points: pts.join(" "), class: "overlay", fill: "none" }));
    place(label, last[0], last[1]);
  }

  private renderShapeSvg(d: Drawing, pane: number, preview = false): { x: number[]; y: number[] } | null {
    if (!preview && !this.serverVisible(d)) return null;
    const xs: number[] = [];
    const ys: number[] = [];
    for (const p of d.points) {
      const x = d.kind === "level" ? 0 : this.xOfTime(p.time);
      const y = this.yOf(p.price);
      if (x === null || y === null) return null;
      xs.push(x);
      ys.push(y);
    }
    const sel = this.selected?.kind === "server" && this.selected.id === d.id;
    const cls = `shape${preview ? " preview" : ""}${sel ? " selected" : ""}${editable(d) ? "" : " other"}`;
    const hitAttrs = (extra: Record<string, string | number> = {}) => ({ "data-id": d.id, class: "hit", ...extra });
    const g = svg("g", {});
    if (d.kind === "level") {
      g.append(svg("line", { x1: 0, y1: ys[0], x2: pane, y2: ys[0], class: cls }));
      if (!preview) g.append(svg("line", hitAttrs({ x1: 0, y1: ys[0], x2: pane, y2: ys[0], "stroke-width": HIT })));
    } else if (d.kind === "note") {
      g.append(svg("circle", { cx: xs[0], cy: ys[0], r: 4, class: `${cls} dot` }));
      if (!preview) g.append(svg("circle", hitAttrs({ cx: xs[0], cy: ys[0], r: HIT / 2 })));
    } else if (d.kind === "box") {
      const x = Math.min(xs[0], xs[1]);
      const y = Math.min(ys[0], ys[1]);
      const rw = Math.abs(xs[1] - xs[0]);
      const rh = Math.abs(ys[1] - ys[0]);
      g.append(svg("rect", { x, y, width: rw, height: rh, class: `${cls} zone` }));
      if (!preview) g.append(svg("rect", hitAttrs({ x: x - 4, y: y - 4, width: rw + 8, height: rh + 8 })));
    } else {
      g.append(svg("line", { x1: xs[0], y1: ys[0], x2: xs[1], y2: ys[1], class: cls }));
      const i1 = this.locate(d.points[0].time);
      const i2 = this.locate(d.points[1].time);
      const lastI = this.bars.length - 1;
      const endI = Math.max(i1, i2);
      const now = this.lineAt(d.points, lastI);
      const xe = this.xOfIndex(lastI);
      const ye = now === null ? null : this.yOf(now);
      if (endI < lastI && i1 !== i2 && xe !== null && ye !== null) {
        const fromX = i1 > i2 ? xs[0] : xs[1];
        const fromY = i1 > i2 ? ys[0] : ys[1];
        g.append(svg("line", { x1: fromX, y1: fromY, x2: xe, y2: ye, class: `${cls} ext` }));
      }
      if (!preview) g.append(svg("line", hitAttrs({ x1: xs[0], y1: ys[0], x2: xs[1], y2: ys[1], "stroke-width": HIT })));
    }
    if (sel && !preview && editable(d) && pointCount(d.kind) === 2) {
      xs.forEach((x, i) => {
        g.append(svg("circle", { cx: x, cy: ys[i], r: 5, class: "handle" }));
        g.append(svg("circle", hitAttrs({ cx: x, cy: ys[i], r: HIT / 2, "data-handle": i })));
      });
    }
    this.svgEl.appendChild(g);
    return { x: xs, y: ys };
  }

  private renderDrawingSvg(d: Drawing, pane: number, place: (el: HTMLElement, x: number, y: number, cls?: string) => void) {
    const at = this.renderShapeSvg(d, pane);
    if (!at) return;
    const inDay = d.timeframe === INTRA_TIMEFRAME;
    // The line as drawn, so its label says the same price.
    const main = drawingLabel(d, inDay ? this.bars : this.daily, inDay && d.kind === "trendline" ? this.lineAt(d.points, this.bars.length - 1) : undefined);
    if (this.selected?.kind === "server" && this.selected.id === d.id) main.classList.add("selected");
    const p = d.points;
    if (d.kind === "level") place(main, pane - 4, at.y[0], "right");
    else if (d.kind === "note") place(main, at.x[0] + 8, at.y[0]);
    else if (d.kind === "box") {
      const right = Math.max(at.x[0], at.x[1]);
      const topI = p[0].price >= p[1].price ? 0 : 1;
      place(main, right + 4, at.y[topI]);
      place(tag(d.id, `bottom ${fmtPrice(p[1 - topI].price)}`, d.src), right + 4, at.y[1 - topI]);
    } else {
      p.forEach((pt, i) => place(tag(d.id, fmtPrice(pt.price), d.src), at.x[i] + 6, at.y[i] - 12));
      const i1 = this.locate(p[0].time);
      const i2 = this.locate(p[1].time);
      const lastI = this.bars.length - 1;
      const now = this.lineAt(p, lastI);
      const xe = this.xOfIndex(lastI);
      const ye = now === null ? null : this.yOf(now);
      if (i1 !== i2 && xe !== null && ye !== null) place(main, xe + 4, ye);
    }
  }
}
