import type { IChartApi, ISeriesApi, SeriesType } from "lightweight-charts";
import { price as fmtPrice } from "../fmt";
import { h, num, note, clear, hint } from "../ui";
import { post, errorOf } from "../api";
import { createDrawing, deleteDrawing, hideDrawing, loadDrawings, updateDrawing } from "./client";
import { DrawingLayer, type Frame, type Selection, type Tool } from "./layer";
import {
  authorLabel,
  capProblem,
  drawingProblems,
  editable,
  findById,
  KIND_NAME,
  TIMEFRAME,
  INTRA_TIMEFRAME,
  formatPointTime,
  pricesOf,
  removeById,
  TEXT_MAX,
  upsert,
  type Bar,
  type Draft,
  type Drawing,
  type Overlay,
  type Point,
} from "./model";
import {
  JZ_DRAW_COLORS,
  JZ_DRAW_TOOLS,
  JZ_TOOL_BY_ID,
  JZ_UTIL_ICONS,
  QT_DRAWINGS_EVENT,
  formatDrawPrice,
  loadQtDrawings,
  longShortLevels,
  saveQtDrawings,
  type JzDrawToolDef,
  type JzExtKind,
  type QtDrawingItem,
} from "../qtdrawings";

export const FIRST_READ_WAIT_MS = 5_000;
export const WAIT_WORDS = "Saving once the drawings have been read…";
export const SLOW_WORDS = "Saved before the drawings could be read: the list is read again once they are.";
export const WEEK_WORDS = "Drawings are made on 1 day or intraday bars.";

const HELP_ALL =
  "JZ Charts tools: Cursor (select, move, resize), Trend line, Ray, Extended line, Horizontal line, Horizontal ray, Vertical line, Parallel channel (3 clicks), Rectangle, Fib retracement, Price range / measure, Long / Short position (R:R), Text note, Snap (OHLC), Alert, Hide, Delete, Clear all. Hold Shift to lock 45°, Ctrl/Cmd to snap OHLC. Delete removes the selected drawing; Escape cancels. Drawings never place orders.";

const SERVER_TOOL_IDS = new Set(["trend", "hline", "rect", "text"]);

function jzToolToLayerTool(def: JzDrawToolDef): Tool {
  if (def.id === "cursor") return "none";
  if (def.id === "measure") return "ruler";
  if (def.serverKind) return def.serverKind;
  return def.id as JzExtKind;
}

function icon24(inner: string): SVGElement {
  const NS = "http://www.w3.org/2000/svg";
  const s = document.createElementNS(NS, "svg");
  s.setAttribute("viewBox", "0 0 24 24");
  s.setAttribute("aria-hidden", "true");
  s.innerHTML = inner;
  return s;
}

function toolButton(
  srLabel: string,
  tip: string,
  svgInner: string,
  attrs: Record<string, string | boolean | EventListener> = {},
): HTMLButtonElement {
  const b = h(
    "button",
    { type: "button", title: srLabel, "data-tip": tip, ...attrs },
    h("span", { class: "sr" }, srLabel),
  ) as HTMLButtonElement;
  b.prepend(icon24(svgInner));
  return b;
}

function utilItems(): readonly [string, string, string][] {
  return [
    ["Snap", "Snap to candle OHLC (Magnet)", JZ_UTIL_ICONS.snap],
    ["Alert", "Alert on selected line or current price", JZ_UTIL_ICONS.alert],
    ["Hide", "Hide/show selected drawing (or all drawings)", JZ_UTIL_ICONS.hide],
    ["Delete", "Delete selected drawing (Delete key)", JZ_UTIL_ICONS.del],
    ["Clear all", "Clear all drawings on this symbol", JZ_UTIL_ICONS.clear],
  ];
}

export function toolsWithoutBars(tools: HTMLElement, info: HTMLElement, why: string) {
  clear(
    tools,
    h(
      "div",
      { class: "draw-bar", role: "toolbar", "aria-label": "Drawing tools (no bars)" },
      ...JZ_DRAW_TOOLS.flatMap((def, i) => {
        const btn = toolButton(def.sr, def.tip, def.svg, { disabled: true, title: def.sr });
        return i === 1 ? [h("hr", {}), btn] : [btn];
      }),
      h("hr", {}),
      ...utilItems().map(([sr, tip, svg]) => toolButton(sr, tip, svg, { disabled: true, title: sr })),
    ),
  );
  clear(info, h("div", { class: "draw-msg quiet" }, note(why, "warn")));
}

const MORE_ICON = '<path d="M5 12h.01M12 12h.01M19 12h.01"/>';

/** Where only a few tools fit, this lays all of them over the chart. */
function moreTools(tools: HTMLElement): HTMLButtonElement {
  return toolButton("More tools", "All drawing tools", MORE_ICON, { class: "draw-more", onclick: () => tools.classList.toggle("all") });
}

/** The list lies over the foot of the chart and opens from its count; what went wrong shows there by itself. */
export function drawingHosts() {
  const info = h("div", { class: "draw-info" });
  const btn = h("button", { type: "button", class: "mini draw-count", title: "Drawings on this chart", "aria-expanded": "false", onclick: () => openList(info, btn, !info.classList.contains("open")) }, "✎") as HTMLButtonElement;
  return { tools: h("div", { class: "draw-tools" }), info, btn };
}

function openList(info: HTMLElement, btn: HTMLElement | undefined, on: boolean) {
  info.classList.toggle("open", on);
  btn?.setAttribute("aria-expanded", String(on));
}

export type Undraw = (() => void) & {
  setFrame: (f: Frame) => void;
  syncBars: (bars: Bar[], daily: Bar[], rawBars?: Frame["rawBars"]) => void;
  rest: () => void;
};

export function mountDrawings(o: {
  symbol: string;
  timeframe?: string;
  chart: IChartApi;
  series: ISeriesApi<SeriesType>;
  bars: Bar[];
  box: HTMLElement;
  tools: HTMLElement;
  info: HTMLElement;
  btn?: HTMLButtonElement;
  onTool?: (t: Tool) => void;
  onAlert?: (info: { price?: number; label?: string }) => void;
}): Undraw {
  let list: Drawing[] = [];
  let qtList: QtDrawingItem[] = loadQtDrawings(o.symbol);
  let overlays: Overlay[] = [];
  let currentTf = o.timeframe ?? TIMEFRAME;
  let bars = o.bars;
  let daily = o.bars;
  let totalCount = 0;
  let readSeq = 0;
  let readDone = false;
  let firstRead: Promise<boolean>;
  let cap = 100;
  let src = "";
  let tool: Tool = "none";
  let selection: Selection = null;
  let editing = false;
  let noteDraft: { draft: Draft; screenAt?: { x: number; y: number } } | null = null;
  let allHidden = false;
  let alive = true;
  let readonly = false;
  let said: string | null = null;

  const msg = h("div", { class: "draw-msg", "aria-live": "polite" });
  const sel = h("div", { class: "draw-sel" });
  const listEl = h("div", { class: "draw-list" });
  const selBar = h("div", { class: "jz-sel-bar", hidden: true });
  selBar.addEventListener("pointerdown", (e) => e.stopPropagation());
  selBar.addEventListener("click", (e) => e.stopPropagation());

  const notePop = h("div", { class: "jz-note-pop", hidden: true });
  notePop.addEventListener("pointerdown", (e) => e.stopPropagation());
  notePop.addEventListener("click", (e) => e.stopPropagation());

  const tipEl = h("div", { class: "jz-tool-tip", role: "tooltip", hidden: true });
  if (typeof document !== "undefined") document.body.append(tipEl);

  const showTip = (btn: HTMLElement) => {
    const text = btn.dataset.tip;
    if (!text) return;
    tipEl.textContent = text;
    tipEl.hidden = false;
    const r = btn.getBoundingClientRect();
    tipEl.style.left = `${Math.round(r.right + 8)}px`;
    tipEl.style.top = `${Math.round(r.top + r.height / 2)}px`;
  };
  const hideTip = () => {
    tipEl.hidden = true;
  };

  const buttons = new Map<Tool, HTMLButtonElement>();
  const toolEls: HTMLElement[] = [];
  for (let i = 0; i < JZ_DRAW_TOOLS.length; i++) {
    const def = JZ_DRAW_TOOLS[i];
    const t = jzToolToLayerTool(def);
    if (i === 1) toolEls.push(h("hr", {}));
    const b = toolButton(def.sr, def.tip, def.svg, {
      class: "draw-pick",
      "aria-pressed": "false",
      onclick: () => {
        hideTip();
        o.tools.classList.remove("all");
        pick(t);
      },
    });
    buttons.set(t, b);
    toolEls.push(b);
  }

  const snapBtn = toolButton("Snap", "Snap to candle OHLC (Magnet)", JZ_UTIL_ICONS.snap, {
    "aria-pressed": "true",
    onclick: () => {
      hideTip();
      setSnap(!layer.snapOn);
    },
  });
  const alertBtn = toolButton("Alert", "Alert on selected line or current price", JZ_UTIL_ICONS.alert, {
    onclick: () => {
      hideTip();
      triggerAlert();
    },
  });
  const hideBtn = toolButton("Hide", "Hide/show selected drawing (or all drawings)", JZ_UTIL_ICONS.hide, {
    "aria-pressed": "false",
    onclick: () => {
      hideTip();
      void toggleHideSelectedOrAll();
    },
  });
  const delBtn = toolButton("Delete", "Delete selected drawing (Delete key)", JZ_UTIL_ICONS.del, {
    onclick: () => {
      hideTip();
      void deleteSelected();
    },
  });
  const clearBtn = toolButton("Clear all", "Clear all drawings on this symbol", JZ_UTIL_ICONS.clear, {
    onclick: () => {
      hideTip();
      void clearAllDrawings();
    },
  });

  const bar = h(
    "div",
    { class: "draw-bar", role: "toolbar", "aria-label": "Drawing tools" },
    ...toolEls,
    h("hr", {}),
    snapBtn,
    alertBtn,
    hideBtn,
    delBtn,
    clearBtn,
  );
  for (const b of bar.querySelectorAll<HTMLButtonElement>("button")) {
    b.addEventListener("pointerenter", () => showTip(b));
    b.addEventListener("focus", () => showTip(b));
    b.addEventListener("pointerleave", hideTip);
    b.addEventListener("blur", hideTip);
  }
  clear(o.tools, bar, moreTools(o.tools), hint(HELP_ALL, "the drawing tools"));
  clear(o.info, msg, sel, listEl);
  o.box.append(selBar, notePop);

  const layer = new DrawingLayer(o.box, o.chart, o.series, o.bars, {
    onDraft: (d, screenAt) => {
      if (d.kind === "note") {
        noteDraft = { draft: d, screenAt };
        editing = false;
        paint();
        return;
      }
      void create(d);
    },
    onMove: (id, points) => void move(id, points),
    onSelect: (id) => {
      selection = id === null ? null : { kind: "server", id };
      editing = false;
      paint();
    },
    onQtCreate: (item) => {
      const created: QtDrawingItem = {
        id: `qtd-${Date.now()}-${Math.random().toString(36).slice(2, 6)}`,
        ...item,
      };
      qtList = [...qtList, created];
      saveQtDrawings(o.symbol, qtList);
      selection = { kind: "qt", id: created.id };
      editing = false;
      setTool("none");
      paint();
    },
    onQtUpdate: (id, patch) => {
      qtList = qtList.map((it) => (it.id === id ? { ...it, ...patch } : it));
      saveQtDrawings(o.symbol, qtList);
      paint();
    },
    onQtSelect: (id) => {
      selection = id === null ? null : { kind: "qt", id };
      editing = false;
      paint();
    },
    onDoubleClickEdit: (s) => {
      selection = s;
      editing = true;
      paint();
    },
    onEmptyClick: () => {
      if (selection || editing) {
        selection = null;
        editing = false;
        paint();
      }
    },
  });

  const onQtEvent = (ev: Event) => {
    const det = (ev as CustomEvent<{ symbol?: string }>).detail;
    if (det?.symbol && det.symbol !== o.symbol.trim().toUpperCase()) return;
    qtList = loadQtDrawings(o.symbol);
    if (selection?.kind === "qt" && !qtList.some((x) => x.id === selection!.id)) selection = null;
    paint();
  };
  if (typeof window !== "undefined") window.addEventListener(QT_DRAWINGS_EVENT, onQtEvent);

  const onDocKey = (e: KeyboardEvent) => {
    const ae = document.activeElement?.tagName;
    if (e.key === "Escape") {
      if (noteDraft) {
        noteDraft = null;
        paint();
        return;
      }
      if (tool !== "none") {
        setTool("none");
        return;
      }
      if (selection || editing) {
        selection = null;
        editing = false;
        return paint();
      }
      o.tools.classList.remove("all");
      openList(o.info, o.btn, false);
      return;
    }
    if (ae === "INPUT" || ae === "TEXTAREA" || ae === "SELECT") return;
    if ((e.key === "Delete" || e.key === "Backspace") && selection) {
      e.preventDefault();
      void deleteSelected();
    }
  };
  if (typeof document !== "undefined") document.addEventListener("keydown", onDocKey);

  function say(text: string | null, kind: "bad" | "warn" | "info" = "bad") {
    said = text;
    // Told by the greyed tools too, so it does not lie over the chart.
    msg.classList.toggle("quiet", text === WEEK_WORDS);
    clear(msg, text ? note(text, kind) : null, text ? h("button", { type: "button", class: "mini", "aria-label": "Close", onclick: () => say(null) }, "×") : null);
  }

  function isServerBackedTool(t: Tool): boolean {
    return t === "level" || t === "trendline" || t === "box" || t === "note";
  }

  function pick(t: Tool) {
    const next = tool === t && t !== "none" ? "none" : t;
    if (next !== "none" && isServerBackedTool(next)) {
      const c = capProblem(Math.max(list.length, totalCount), cap);
      if (c) return say(c, "warn");
    }
    say(null);
    noteDraft = null;
    setTool(next);
  }

  function setTool(t: Tool) {
    tool = t;
    for (const [k, b] of buttons) b.setAttribute("aria-pressed", String(k === t));
    layer.setTool(t);
    paintSelBar();
    o.onTool?.(t);
  }

  function setSnap(on: boolean) {
    layer.snapOn = on;
    snapBtn.setAttribute("aria-pressed", String(on));
  }

  function selectedServer(): Drawing | undefined {
    return selection?.kind === "server" ? findById(list, selection.id) : undefined;
  }

  function selectedQt(): QtDrawingItem | undefined {
    return selection?.kind === "qt" ? qtList.find((x) => x.id === selection!.id) : undefined;
  }

  function triggerAlert() {
    const sd = selectedServer();
    if (sd && sd.points[0]) {
      return o.onAlert?.({ price: sd.points[0].price, label: sd.text || KIND_NAME[sd.kind] });
    }
    const qd = selectedQt();
    if (qd && qd.points[0]) {
      const def = JZ_TOOL_BY_ID[qd.type];
      return o.onAlert?.({ price: qd.points[0].price, label: qd.text || def?.label || qd.type });
    }
    o.onAlert?.({});
  }

  async function toggleHideSelectedOrAll() {
    const sd = selectedServer();
    if (sd && !readonly) {
      await setHidden(sd.id, !sd.hidden);
      return;
    }
    const qd = selectedQt();
    if (qd) {
      qtList = qtList.map((it) => (it.id === qd.id ? { ...it, hidden: !it.hidden } : it));
      saveQtDrawings(o.symbol, qtList);
      paint();
      return;
    }
    allHidden = !allHidden;
    hideBtn.setAttribute("aria-pressed", String(allHidden));
    paint();
  }

  async function deleteSelected() {
    const sd = selectedServer();
    if (sd && !readonly) {
      await remove(sd.id);
      return;
    }
    const qd = selectedQt();
    if (qd) {
      qtList = qtList.filter((it) => it.id !== qd.id);
      saveQtDrawings(o.symbol, qtList);
      selection = null;
      editing = false;
      paint();
    }
  }

  async function clearAllDrawings() {
    if (qtList.length) {
      qtList = [];
      saveQtDrawings(o.symbol, []);
    }
    if (!readonly) {
      const mine = list.filter((d) => editable(d));
      for (const d of mine) await remove(d.id);
    }
    selection = null;
    editing = false;
    paint();
  }

  function setFrame(f: Frame) {
    const nextTf = f.timeframe ?? TIMEFRAME;
    const tfChanged = nextTf !== currentTf;
    const roChanged = f.readonly !== readonly;
    readonly = f.readonly;
    bars = f.bars;
    daily = f.daily;
    layer.setFrame(f);
    for (const def of JZ_DRAW_TOOLS) {
      const t = jzToolToLayerTool(def);
      const b = buttons.get(t);
      if (!b) continue;
      b.disabled = readonly && SERVER_TOOL_IDS.has(def.id);
      b.title = b.disabled ? WEEK_WORDS : def.sr;
    }
    snapBtn.disabled = false;
    if (readonly) {
      noteDraft = null;
      editing = false;
      if (isServerBackedTool(tool)) setTool("none");
      say(WEEK_WORDS, "info");
    } else if (said === WEEK_WORDS) say(null);
    if (tfChanged) {
      currentTf = nextTf;
      noteDraft = null;
      editing = false;
      if (selection?.kind === "server") selection = null;
      list = list.filter((d) => d.timeframe === nextTf || (nextTf === INTRA_TIMEFRAME && d.timeframe === TIMEFRAME && d.kind === "level"));
      paint();
      startRead();
    } else paint(!roChanged && !!(noteDraft || editing));
  }

  function syncBars(nextBars: Bar[], nextDaily: Bar[], rawBars?: Frame["rawBars"]) {
    bars = nextBars;
    daily = nextDaily;
    layer.syncBars(bars, daily, rawBars);
  }

  function paint(keepInput = false) {
    const visServer = allHidden ? [] : list.filter((d) => !d.hidden);
    const visQt = allHidden ? [] : qtList.filter((d) => !d.hidden);
    layer.setData(visServer, overlays, selection, visQt);
    const sd = selectedServer();
    const qd = selectedQt();
    delBtn.disabled = !(sd && !readonly) && !qd;
    hideBtn.disabled = false;
    if (!keepInput) {
      o.info.classList.toggle("editing", editing || (noteDraft !== null && !(o.box.clientWidth > 0)));
      paintSel();
      paintSelBar();
      paintNotePop();
    }
    paintList();
  }

  function pricesLine(d: Drawing): HTMLElement {
    return h(
      "span",
      { class: "d-prices" },
      ...pricesOf(d, d.timeframe === INTRA_TIMEFRAME ? bars : daily).map(([what, p], i) => [i ? " · " : "", h("span", { class: "dim" }, `${what} `), num(fmtPrice(p), d.src)]),
    );
  }

  function timeframeChip(d: Drawing) {
    return currentTf === INTRA_TIMEFRAME && d.timeframe === TIMEFRAME ? h("span", { class: "chip" }, "1D") : null;
  }

  function paintNotePop() {
    if (!noteDraft || !(o.box.clientWidth > 0)) {
      notePop.hidden = true;
      clear(notePop);
      return;
    }
    const { draft, screenAt } = noteDraft;
    const input = h("input", {
      type: "text",
      maxlength: TEXT_MAX,
      placeholder: "Note text…",
      "aria-label": "Floating note text",
    }) as HTMLInputElement;
    const form = h(
      "form",
      {
        class: "jz-note-form",
        onsubmit: (e: Event) => {
          e.preventDefault();
          noteDraft = null;
          void create({ ...draft, text: input.value });
        },
      },
      input,
      h("button", { type: "submit", class: "mini primary" }, "Place"),
      h("button", { type: "button", class: "mini quiet", onclick: () => ((noteDraft = null), paint()) }, "×"),
    );
    clear(notePop, form);
    const left = Math.max(8, Math.min(o.box.clientWidth - 220, Math.round(screenAt?.x ?? 24)));
    const top = Math.max(8, Math.min((o.box.clientHeight || 300) - 52, Math.round(screenAt?.y ?? 24)));
    notePop.style.left = `${left}px`;
    notePop.style.top = `${top}px`;
    notePop.hidden = false;
    input.focus();
  }

  function paintSelBar() {
    const sd = selectedServer();
    const qd = selectedQt();
    if (tool !== "none" || (!sd && !qd)) {
      selBar.hidden = true;
      clear(selBar);
      return;
    }
    const kids: (HTMLElement | null)[] = [];
    if (qd) {
      const def = JZ_TOOL_BY_ID[qd.type];
      let readout = def?.label ?? qd.type;
      if ((qd.type === "long" || qd.type === "short") && qd.points.length >= 2) {
        const { stop, target, rr } = longShortLevels(qd);
        readout = `${qd.type === "long" ? "Long" : "Short"} · E ${formatDrawPrice(qd.points[0].price)} · S ${formatDrawPrice(stop)} · T ${formatDrawPrice(target)} · ${rr.toFixed(1)}R`;
      }
      kids.push(h("span", { class: "jz-sel-lbl" }, readout));
      kids.push(
        h(
          "div",
          { class: "jz-sel-colors", role: "group", "aria-label": "Drawing color" },
          ...JZ_DRAW_COLORS.map((c) =>
            h("button", {
              type: "button",
              class: `jz-swatch${(qd.color ?? "#2962ff") === c ? " active" : ""}`,
              style: `background:${c}`,
              "aria-label": `Color ${c}`,
              onclick: () => {
                qtList = qtList.map((it) => (it.id === qd.id ? { ...it, color: c } : it));
                saveQtDrawings(o.symbol, qtList);
                paint();
              },
            }),
          ),
        ),
      );
      if (qd.type === "long" || qd.type === "short") {
        const rrInp = h("input", {
          type: "number",
          class: "jz-rr-in",
          step: "0.1",
          min: "0.2",
          max: "20",
          "aria-label": "Custom R:R",
          value: String(qd.rr ?? 2),
          onchange: () => {
            const v = Number(rrInp.value);
            if (!Number.isFinite(v) || v < 0.2 || v > 20) return;
            qtList = qtList.map((it) => (it.id === qd.id ? { ...it, rr: v } : it));
            saveQtDrawings(o.symbol, qtList);
            paint();
          },
        }) as HTMLInputElement;
        kids.push(
          h(
            "div",
            { class: "jz-sel-rr" },
            ...[1, 1.5, 2, 3].map((r) =>
              h(
                "button",
                {
                  type: "button",
                  class: "mini",
                  "aria-pressed": String(Math.abs((qd.rr ?? 2) - r) < 0.01),
                  onclick: () => {
                    qtList = qtList.map((it) => (it.id === qd.id ? { ...it, rr: r } : it));
                    saveQtDrawings(o.symbol, qtList);
                    paint();
                  },
                },
                `${r}R`,
              ),
            ),
            rrInp,
          ),
        );
      }
      kids.push(
        h("button", { type: "button", class: "mini", onclick: () => triggerAlert() }, "Alert"),
        h(
          "button",
          {
            type: "button",
            class: "mini",
            onclick: () => {
              qtList = qtList.map((it) => (it.id === qd.id ? { ...it, hidden: !it.hidden } : it));
              saveQtDrawings(o.symbol, qtList);
              paint();
            },
          },
          qd.hidden ? "Show" : "Hide",
        ),
        h("button", { type: "button", class: "mini bad", onclick: () => void deleteSelected() }, "Delete"),
      );
    } else if (sd) {
      const mine = editable(sd);
      kids.push(h("span", { class: "jz-sel-lbl" }, `${KIND_NAME[sd.kind]} ${sd.points[0] ? fmtPrice(sd.points[0].price) : ""}${sd.text ? ` · ${sd.text}` : ""}`));
      if (!readonly && (sd.kind === "level" || (sd.kind === "trendline" && sd.timeframe === TIMEFRAME))) {
        for (const cond of ["below", "above"] as const) {
          kids.push(
            h(
              "button",
              {
                type: "button",
                class: "mini",
                onclick: async () => {
                  const r = await post("/api/watches", { kind: "price", symbol: o.symbol, cond, drawing_id: sd.id });
                  const e = errorOf(r);
                  say(e ?? `Watch ${r.data.id}: ${r.data.label}. It tells you when it fires; it never sends.`, e ? "bad" : "info");
                },
              },
              `Watch ${cond}`,
            ),
          );
        }
      }
      if (!readonly && mine) {
        kids.push(
          h("button", { type: "button", class: "mini", onclick: () => ((editing = true), paint()) }, sd.kind === "note" ? "Edit text" : "Edit label"),
        );
      }
      if (!readonly) {
        kids.push(
          h("button", { type: "button", class: "mini", onclick: () => triggerAlert() }, "Alert"),
          h("button", { type: "button", class: "mini", onclick: () => void setHidden(sd.id, !sd.hidden) }, sd.hidden ? "Show" : "Hide"),
          h("button", { type: "button", class: "mini bad", onclick: () => void remove(sd.id) }, "Delete"),
        );
      }
    }
    clear(selBar, ...kids);
    selBar.hidden = false;
  }

  function paintSel() {
    if (noteDraft) {
      const { draft } = noteDraft;
      const input = h("input", { type: "text", maxlength: TEXT_MAX, placeholder: "The note", "aria-label": "Note text" }) as HTMLInputElement;
      const f = h(
        "form",
        {
          class: "draw-edit",
          onsubmit: (e: Event) => {
            e.preventDefault();
            noteDraft = null;
            void create({ ...draft, text: input.value });
          },
        },
        h("span", { class: "dim small" }, `Note at ${fmtPrice(draft.points[0].price)}, ${formatPointTime(draft.points[0].time)}`),
        input,
        h("button", { type: "submit", class: "primary" }, "Place note"),
        h("button", { type: "button", class: "quiet", onclick: () => ((noteDraft = null), paint()) }, "Cancel"),
      );
      clear(sel, f);
      if (!(o.box.clientWidth > 0)) input.focus();
      return;
    }
    const qd = selectedQt();
    if (qd) {
      const def = JZ_TOOL_BY_ID[qd.type];
      return clear(
        sel,
        h(
          "div",
          { class: "draw-card" },
          h("div", {}, h("strong", {}, def?.label ?? qd.type), " ", h("span", { class: "chip" }, "JZ Charts"), qd.hidden ? h("span", { class: "dim small" }, " hidden") : null),
          h(
            "div",
            { class: "actions" },
            h("button", { type: "button", onclick: () => triggerAlert() }, "Alert"),
            h(
              "button",
              {
                type: "button",
                onclick: () => {
                  qtList = qtList.map((it) => (it.id === qd.id ? { ...it, hidden: !it.hidden } : it));
                  saveQtDrawings(o.symbol, qtList);
                  paint();
                },
              },
              qd.hidden ? "Show" : "Hide",
            ),
            h("button", { type: "button", class: "bad", onclick: () => void deleteSelected() }, "Delete"),
          ),
        ),
      );
    }
    const d = selectedServer();
    if (!d) return clear(sel);
    if (readonly) {
      return clear(
        sel,
        h(
          "div",
          { class: "draw-card" },
          h("div", {}, h("strong", {}, KIND_NAME[d.kind]), " ", h("span", { class: `chip${editable(d) ? "" : " other"}` }, authorLabel(d.author))),
          pricesLine(d),
          d.text ? h("div", { class: "d-text" }, d.text) : null,
        ),
      );
    }
    const mine = editable(d);
    let edit: HTMLElement | null = null;
    if (editing && mine) {
      const input = h("input", { type: "text", maxlength: TEXT_MAX, "aria-label": "Text" }) as HTMLInputElement;
      input.value = d.text;
      edit = h(
        "form",
        {
          class: "draw-edit",
          onsubmit: (e: Event) => {
            e.preventDefault();
            editing = false;
            void change(d.id, { points: d.points, text: input.value });
          },
        },
        input,
        h("button", { type: "submit", class: "primary" }, "Save"),
        h("button", { type: "button", class: "quiet", onclick: () => ((editing = false), paint()) }, "Cancel"),
      );
    }
    clear(
      sel,
      h(
        "div",
        { class: "draw-card" },
        h("div", {}, h("strong", {}, KIND_NAME[d.kind]), " ", h("span", { class: `chip${mine ? "" : " other"}` }, authorLabel(d.author)), timeframeChip(d), d.hidden ? h("span", { class: "dim small" }, " hidden") : null),
        pricesLine(d),
        d.text ? h("div", { class: "d-text" }, d.text) : null,
        d.kind === "level" || (d.kind === "trendline" && d.timeframe === TIMEFRAME)
          ? h(
              "div",
              { class: "actions" },
              ...(["below", "above"] as const).map((cond) =>
                h(
                  "button",
                  {
                    type: "button",
                    onclick: async () => {
                      const r = await post("/api/watches", { kind: "price", symbol: o.symbol, cond, drawing_id: d.id });
                      const e = errorOf(r);
                      say(e ?? `Watch ${r.data.id}: ${r.data.label}. It tells you when it fires; it never sends.`, e ? "bad" : "info");
                    },
                  },
                  `Watch ${cond}`,
                ),
              ),
            )
          : null,
        !editing
          ? h(
              "div",
              { class: "actions" },
              mine ? h("button", { type: "button", onclick: () => ((editing = true), paint()) }, d.kind === "note" ? "Edit text" : "Edit label") : null,
              h("button", { type: "button", onclick: () => void setHidden(d.id, !d.hidden) }, d.hidden ? "Show" : "Hide"),
              h("button", { type: "button", class: "bad", onclick: () => void remove(d.id) }, "Delete"),
            )
          : null,
        edit,
      ),
    );
    edit?.querySelector("input")?.focus();
  }

  function paintList() {
    if (o.btn) o.btn.textContent = `✎ ${list.length + qtList.length}`;
    if (!list.length && !qtList.length) {
      return clear(listEl, h("p", { class: "dim small" }, "No drawings on this chart yet."), srcLine());
    }
    const serverRows = list.map((d) =>
      h(
        "li",
        { class: selection?.kind === "server" && selection.id === d.id ? "selected" : "" },
        h(
          "button",
          {
            type: "button",
            class: "link",
            onclick: () => {
              selection = { kind: "server", id: d.id };
              editing = false;
              paint();
            },
          },
          h("strong", {}, KIND_NAME[d.kind]),
          " ",
          h("span", { class: `chip${editable(d) ? "" : " other"}` }, authorLabel(d.author)),
          timeframeChip(d),
          d.hidden ? h("span", { class: "dim" }, " (hidden)") : null,
          d.text ? h("span", { class: "d-text" }, ` ${d.text}`) : null,
        ),
        pricesLine(d),
      ),
    );
    const qtRows = qtList.map((q) => {
      const def = JZ_TOOL_BY_ID[q.type];
      return h(
        "li",
        { class: selection?.kind === "qt" && selection.id === q.id ? "selected" : "" },
        h(
          "button",
          {
            type: "button",
            class: "link",
            onclick: () => {
              selection = { kind: "qt", id: q.id };
              editing = false;
              paint();
            },
          },
          h("strong", {}, def?.label ?? q.type),
          " ",
          h("span", { class: "chip" }, "JZ"),
          q.hidden ? h("span", { class: "dim" }, " (hidden)") : null,
        ),
        q.points[0] ? h("span", { class: "d-prices" }, formatDrawPrice(q.points[0].price)) : null,
      );
    });
    clear(listEl, h("ul", { class: "matches draw-items" }, ...serverRows, ...qtRows), srcLine());
  }

  function srcLine(): HTMLElement {
    const extNote = qtList.length ? ` · ${qtList.length} JZ` : "";
    return h(
      "p",
      { class: "dim small" },
      num(totalCount > list.length ? `${list.length} shown (${totalCount} of ${cap} drawings)` : `${list.length} of ${cap} drawings`, src || null),
      extNote,
      overlays.length ? ` · ${overlays.length} strategy line${overlays.length === 1 ? "" : "s"}` : "",
    );
  }

  function startRead() {
    readDone = false;
    firstRead = refresh();
  }

  async function refresh(tf = currentTf): Promise<boolean> {
    const seq = ++readSeq;
    try {
      const r = await loadDrawings(o.symbol, tf);
      if (!alive || seq !== readSeq || tf !== currentTf) return false;
      if (!r.ok) {
        say(r.error);
        return false;
      }
      list = r.value.drawings;
      overlays = r.value.overlays;
      cap = r.value.cap;
      totalCount = r.value.total ?? list.length;
      src = r.value.src;
      if (selection?.kind === "server" && !findById(list, selection.id)) selection = null;
      paint(!!(noteDraft || editing));
      return true;
    } finally {
      if (alive && seq === readSeq && tf === currentTf) readDone = true;
    }
  }

  async function create(d: Draft) {
    const tf = currentTf;
    if (!readDone) {
      say(WAIT_WORDS, "info");
      let t: ReturnType<typeof setTimeout> | undefined;
      await Promise.race([firstRead, new Promise((r) => (t = setTimeout(r, FIRST_READ_WAIT_MS)))]);
      clearTimeout(t);
      if (!alive || tf !== currentTf) return;
    }
    const problems = drawingProblems(d, { count: Math.max(list.length, totalCount), cap }, tf);
    if (problems.length) {
      say(problems.join(" "));
      return paint();
    }
    const r = await createDrawing(o.symbol, d, tf);
    if (!alive || tf !== currentTf) return;
    if (!r.ok) {
      say(r.error);
      await refresh();
      return;
    }
    if (readDone) say(null);
    else {
      say(SLOW_WORDS, "warn");
      void firstRead.then(() => alive && tf === currentTf && refresh().then((ok) => ok && say(null)));
    }
    list = upsert(list, r.value);
    totalCount = Math.max(totalCount + 1, list.length);
    selection = { kind: "server", id: r.value.id };
    editing = false;
    setTool("none");
    paint();
  }

  async function change(id: number, c: { points: Point[]; text: string }) {
    const tf = currentTf;
    const before = findById(list, id);
    if (!before) return;
    const problems = drawingProblems({ kind: before.kind, points: c.points, text: c.text }, undefined, before.timeframe);
    if (problems.length) {
      say(problems.join(" "));
      return paint();
    }
    list = upsert(list, { ...before, points: c.points, text: c.text });
    paint();
    const r = await updateDrawing(id, c);
    if (!alive || tf !== currentTf) return;
    if (!r.ok) {
      say(r.error);
      if (!(await refresh()) && alive && tf === currentTf) {
        list = upsert(list, before);
        paint();
      }
      return;
    }
    say(null);
    list = upsert(list, r.value);
    paint();
  }

  function move(id: number, points: Point[]) {
    const d = findById(list, id);
    if (d) return change(id, { points, text: d.text });
  }

  async function setHidden(id: number, hidden: boolean) {
    const tf = currentTf;
    const before = findById(list, id);
    if (!before) return;
    list = upsert(list, { ...before, hidden });
    paint();
    const r = await hideDrawing(id, hidden);
    if (!alive || tf !== currentTf) return;
    if (!r.ok) {
      say(r.error);
      list = upsert(list, before);
      return paint();
    }
    say(null);
    list = upsert(list, r.value);
    paint();
  }

  async function remove(id: number) {
    const tf = currentTf;
    const before = findById(list, id);
    if (!before) return;
    list = removeById(list, id);
    if (selection?.kind === "server" && selection.id === id) selection = null;
    paint();
    const r = await deleteDrawing(id);
    if (!alive || tf !== currentTf) return;
    if (!r.ok) {
      say(r.error);
      if (!(await refresh()) && alive && tf === currentTf) {
        list = upsert(list, before);
        paint();
      }
      return;
    }
    totalCount = Math.max(0, totalCount - 1);
    paintList();
    say(null);
  }

  setTool("none");
  paint();
  startRead();

  const undraw = () => {
    alive = false;
    hideTip();
    tipEl.remove();
    selBar.remove();
    notePop.remove();
    if (typeof window !== "undefined") window.removeEventListener(QT_DRAWINGS_EVENT, onQtEvent);
    if (typeof document !== "undefined") document.removeEventListener("keydown", onDocKey);
    layer.dispose();
    clear(o.tools);
    clear(o.info);
    if (o.btn) o.btn.textContent = "✎";
  };
  return Object.assign(undraw, { setFrame, syncBars, rest: () => setTool("none") });
}
