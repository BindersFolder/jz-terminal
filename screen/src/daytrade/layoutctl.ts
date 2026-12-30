import { h } from "../ui";
import {
  DOCK_MAX_H,
  DOCK_MAX_W,
  DOCK_MIN_H,
  DOCK_MIN_W,
  FLOAT_MIN_H,
  FLOAT_MIN_W,
  TILE_MAX_CHART_H,
  TILE_MAX_W,
  TILE_MIN_CHART_H,
  TILE_MIN_W,
  type DockSide,
  type FloatBox,
  type TileSizePref,
} from "./prefs";

let topZ = 40;

export function bringToFront(el: HTMLElement): number {
  topZ += 1;
  el.style.zIndex = String(topZ);
  return topZ;
}

function viewport(): { w: number; h: number } {
  if (typeof window === "undefined") return { w: 1440, h: 900 };
  return {
    w: window.innerWidth > 0 ? window.innerWidth : 1440,
    h: window.innerHeight > 0 ? window.innerHeight : 900,
  };
}

export function clampFloatBox(
  box: { x: number; y: number; w: number; h: number },
  minW = FLOAT_MIN_W,
  minH = FLOAT_MIN_H,
): { x: number; y: number; w: number; h: number } {
  const vp = viewport();
  const maxW = Math.max(minW, vp.w - 16);
  const maxH = Math.max(minH, vp.h - 24);
  const w = Math.round(Math.max(minW, Math.min(maxW, box.w)));
  const hPx = Math.round(Math.max(minH, Math.min(maxH, box.h)));
  const minX = 120 - w;
  const maxX = Math.max(0, vp.w - 120);
  const maxY = Math.max(0, vp.h - 48);
  const x = Math.round(Math.max(minX, Math.min(maxX, box.x)));
  const y = Math.round(Math.max(0, Math.min(maxY, box.y)));
  return { x, y, w, h: hPx };
}

export function applyFloatStyle(el: HTMLElement, box: FloatBox | undefined, minW = FLOAT_MIN_W, minH = FLOAT_MIN_H): void {
  const on = Boolean(box?.floating);
  el.classList.toggle("is-floating", on);
  if (!on || !box) {
    el.style.left = "";
    el.style.top = "";
    el.style.width = "";
    el.style.height = "";
    el.style.zIndex = "";
    return;
  }
  const c = clampFloatBox(box, minW, minH);
  el.style.left = `${c.x}px`;
  el.style.top = `${c.y}px`;
  el.style.width = `${c.w}px`;
  el.style.height = `${c.h}px`;
  bringToFront(el);
}

const INTERACTIVE_RE = "button, input, select, a, textarea, option, .fold-pop";

function capturePointer(target: Element, pointerId: number) {
  try {
    (target as HTMLElement).setPointerCapture?.(pointerId);
  } catch {
    // jsdom or unsupported pointer capture
  }
}

function releasePointer(target: Element, pointerId: number) {
  try {
    if ((target as HTMLElement).hasPointerCapture?.(pointerId)) {
      (target as HTMLElement).releasePointerCapture?.(pointerId);
    }
  } catch {
    // ignore
  }
}

/** A press that may start a drag: the main button alone, not a second finger nor a Mac's ctrl-click. */
const mayStart = (e: PointerEvent) => e.button === 0 && !e.ctrlKey && e.isPrimary !== false;

/**
 * Follows one press until it is let go. Another finger is not it, and a mouse that moves with its button no longer down was let go unseen;
 * Safari's engine can say 0 all through a drag, so 0 counts only once a button was said to be down.
 * done: let go here, not cancelled. Returns what ends it early.
 */
function follow(e: PointerEvent, handle: Element, move: (ev: PointerEvent) => void, end: (ev: PointerEvent, done: boolean) => void): () => void {
  let down = e.buttons > 0;
  const stop = () => {
    window.removeEventListener("pointermove", onMove);
    window.removeEventListener("pointerup", onUp);
    window.removeEventListener("pointercancel", onCancel);
    releasePointer(handle, e.pointerId);
  };
  const finish = (ev: PointerEvent, done: boolean) => {
    if (ev.pointerId !== e.pointerId) return;
    stop();
    end(ev, done);
  };
  const onUp = (ev: PointerEvent) => finish(ev, true);
  const onCancel = (ev: PointerEvent) => finish(ev, false);
  const onMove = (ev: PointerEvent) => {
    if (ev.pointerId !== e.pointerId) return;
    if (ev.pointerType === "mouse" && down && ev.buttons === 0) return finish(ev, false);
    down ||= ev.buttons > 0;
    move(ev);
  };
  window.addEventListener("pointermove", onMove);
  window.addEventListener("pointerup", onUp);
  window.addEventListener("pointercancel", onCancel);
  return stop;
}

/** A floating box wholly inside the window and above its bottom bar. */
export function insideWindow(box: { x: number; y: number; w: number; h: number }): { x: number; y: number; w: number; h: number } {
  const vp = viewport();
  const w = Math.min(box.w, vp.w - 16);
  const hPx = Math.min(box.h, vp.h - 56);
  return { x: Math.max(0, Math.min(vp.w - w, box.x)), y: Math.max(0, Math.min(vp.h - hPx - 48, box.y)), w, h: hPx };
}

export interface DropHit {
  target: HTMLElement;
  hint: string;
  apply: () => void;
}

export interface FloatingDragOpts {
  el: HTMLElement;
  handle: HTMLElement;
  isFloating: () => boolean;
  getBox: () => FloatBox;
  onCommit: (patch: { x: number; y: number }) => void;
  onDropCheck?: (x: number, y: number) => DropHit | null;
}

export function wireFloatingDrag(opts: FloatingDragOpts): void {
  opts.el.addEventListener("pointerdown", () => {
    if (opts.isFloating()) bringToFront(opts.el);
  });

  opts.handle.addEventListener("pointerdown", (e: PointerEvent) => {
    if (!opts.isFloating() || !mayStart(e)) return;
    const t = e.target as Element | null;
    if (t && t.closest(INTERACTIVE_RE)) return;
    e.preventDefault();
    bringToFront(opts.el);
    const start = clampFloatBox(opts.getBox());
    const startX = e.clientX;
    const startY = e.clientY;
    let curX = start.x;
    let curY = start.y;
    let activeHit: DropHit | null = null;
    let hintEl: HTMLElement | null = null;

    const clearDrop = () => {
      activeHit?.target.classList.remove("dt-drop-target");
      activeHit = null;
      hintEl?.remove();
      hintEl = null;
    };

    const showHint = (hit: DropHit, x: number, y: number) => {
      if (!hintEl) {
        hintEl = h("div", { class: "dt-drop-hint" }, hit.hint);
        document.body.append(hintEl);
      } else if (hintEl.textContent !== hit.hint) {
        hintEl.textContent = hit.hint;
      }
      hintEl.style.left = `${Math.round(x + 14)}px`;
      hintEl.style.top = `${Math.round(y + 14)}px`;
    };

    opts.el.classList.add("is-dragging");
    capturePointer(opts.handle, e.pointerId);

    const onMove = (ev: PointerEvent) => {
      const next = clampFloatBox({
        x: start.x + (ev.clientX - startX),
        y: start.y + (ev.clientY - startY),
        w: start.w,
        h: start.h,
      });
      curX = next.x;
      curY = next.y;
      opts.el.style.left = `${curX}px`;
      opts.el.style.top = `${curY}px`;
      if (opts.onDropCheck) {
        const hit = opts.onDropCheck(ev.clientX, ev.clientY);
        if (hit?.target !== activeHit?.target) {
          activeHit?.target.classList.remove("dt-drop-target");
          activeHit = hit;
          activeHit?.target.classList.add("dt-drop-target");
        }
        if (hit) showHint(hit, ev.clientX, ev.clientY);
        else {
          hintEl?.remove();
          hintEl = null;
        }
      }
    };

    follow(e, opts.handle, onMove, (_ev, done) => {
      opts.el.classList.remove("is-dragging");
      const dropped = done ? activeHit : null;
      clearDrop();
      dropped?.apply();
      // Let go over nothing, or refused there: it stays where it is.
      if (opts.isFloating() && (curX !== start.x || curY !== start.y)) opts.onCommit({ x: curX, y: curY });
    });
  });
}

export interface DockedDragOpts {
  el: HTMLElement;
  handle: HTMLElement;
  isFloating: () => boolean;
  onDropCheck: (x: number, y: number) => DropHit | null;
  /** Let go over nothing: the box it was let go at. */
  onFloat: (box: { x: number; y: number; w: number; h: number }) => void;
}

const DRAG_START_PX = 6;
const DRAG_FLOAT_PX = 60;
/** This near the window's top or bottom bar a drag scrolls the page. */
const EDGE_PX = 40;
const EDGE_STEP = 14;
/** The height a floating tile needs to show its chart, its order area and its Send. */
export const FLOAT_TALL = 720;

/** Moves a docked tile or group by its title bar: onto another to change places or group, or onto empty space to float it there. */
export function wireDockedDrag(opts: DockedDragOpts): void {
  opts.handle.addEventListener("pointerdown", (e: PointerEvent) => {
    if (opts.isFloating() || !mayStart(e)) return;
    if ((e.target as Element | null)?.closest(INTERACTIVE_RE)) return;
    const from = opts.el.getBoundingClientRect();
    const start = { x: e.clientX, y: e.clientY };
    const scroll0 = window.scrollY;
    // The page's end as it is now: what is dragged past it does not make it longer.
    const scrollEnd = Math.max(0, document.documentElement.scrollHeight - viewport().h);
    let last = start;
    let seenScroll = scroll0;
    let moving = false;
    let frame = 0;
    let hit: DropHit | null = null;
    let hintEl: HTMLElement | null = null;

    const far = () => Math.hypot(last.x - start.x, last.y - start.y) >= DRAG_FLOAT_PX;

    const paint = () => {
      // Not a transform: that would carry a floating Level 2 inside a group along.
      opts.el.style.left = `${Math.round(last.x - start.x)}px`;
      opts.el.style.top = `${Math.round(last.y - start.y + window.scrollY - scroll0)}px`;
      const next = opts.onDropCheck(last.x, last.y);
      if (next?.target !== hit?.target) {
        hit?.target.classList.remove("dt-drop-target");
        next?.target.classList.add("dt-drop-target");
      }
      hit = next;
      if (!hintEl) return;
      hintEl.textContent = hit ? hit.hint : far() ? "Let go to float it here" : "Keep dragging to move it";
      hintEl.style.left = `${Math.round(last.x + 14)}px`;
      hintEl.style.top = `${Math.round(last.y + 14)}px`;
    };

    const onFrame = () => {
      // Only when dragged towards that edge: a press that began beside it scrolls nothing.
      const up = last.y < Math.min(EDGE_PX, start.y - DRAG_START_PX);
      const down = last.y > Math.max(viewport().h - 48 - EDGE_PX, start.y + DRAG_START_PX);
      const by = up ? -EDGE_STEP : down ? EDGE_STEP : 0;
      const to = Math.max(0, Math.min(scrollEnd, window.scrollY + by));
      if (by && to !== window.scrollY) window.scrollTo(window.scrollX, to);
      if (window.scrollY !== seenScroll) {
        seenScroll = window.scrollY;
        paint();
      }
      frame = requestAnimationFrame(onFrame);
    };

    const tidy = () => {
      window.removeEventListener("keydown", onKey, true);
      cancelAnimationFrame(frame);
      document.body.classList.remove("dt-moving");
      opts.el.classList.remove("is-dragging");
      if (moving) opts.el.style.left = opts.el.style.top = "";
      hit?.target.classList.remove("dt-drop-target");
      hintEl?.remove();
      hintEl = null;
    };

    const onMove = (ev: PointerEvent) => {
      last = { x: ev.clientX, y: ev.clientY };
      if (!moving) {
        if (Math.hypot(last.x - start.x, last.y - start.y) < DRAG_START_PX) return;
        moving = true;
        capturePointer(opts.handle, e.pointerId);
        document.body.classList.add("dt-moving");
        opts.el.classList.add("is-dragging");
        hintEl = h("div", { class: "dt-drop-hint" });
        document.body.append(hintEl);
        frame = requestAnimationFrame(onFrame);
      }
      paint();
    };

    const stop = follow(e, opts.handle, onMove, (ev, done) => {
      last = { x: ev.clientX, y: ev.clientY };
      const at = moving && done ? opts.onDropCheck(last.x, last.y) : null;
      tidy();
      if (!moving || !done) return;
      if (at) at.apply();
      else if (far()) {
        const vp = viewport();
        const w = Math.min(from.width, vp.w * 0.6);
        const grab = from.width > 0 ? (start.x - from.left) / from.width : 0;
        opts.onFloat(insideWindow({ x: last.x - grab * w, y: from.top + last.y - start.y, w, h: Math.min(from.height, Math.max(FLOAT_TALL, vp.h * 0.75)) }));
      }
    });

    const onKey = (ev: KeyboardEvent) => {
      if (ev.key !== "Escape" || !moving) return;
      ev.preventDefault();
      ev.stopPropagation();
      stop();
      tidy();
    };
    window.addEventListener("keydown", onKey, true);
  });
}

export interface FloatingResizeOpts {
  el: HTMLElement;
  isFloating: () => boolean;
  getBox: () => FloatBox;
  minW?: number;
  minH?: number;
  onCommit: (box: { x: number; y: number; w: number; h: number }) => void;
}

export function wireFloatingResize(opts: FloatingResizeOpts): void {
  const minW = opts.minW ?? FLOAT_MIN_W;
  const minH = opts.minH ?? FLOAT_MIN_H;
  const edges: Array<"e" | "w" | "s" | "se"> = ["e", "w", "s", "se"];

  for (const edge of edges) {
    const rh = h("div", {
      class: `dt-rh dt-rh-${edge}`,
      "aria-hidden": "true",
      title: "Drag to resize",
    });
    opts.el.append(rh);

    rh.addEventListener("pointerdown", (e: PointerEvent) => {
      if (!opts.isFloating() || !mayStart(e)) return;
      e.preventDefault();
      e.stopPropagation();
      bringToFront(opts.el);
      const start = clampFloatBox(opts.getBox(), minW, minH);
      const startX = e.clientX;
      const startY = e.clientY;
      let latest = { ...start };
      opts.el.classList.add("is-resizing");
      capturePointer(rh, e.pointerId);

      const onMove = (ev: PointerEvent) => {
        const dx = ev.clientX - startX;
        const dy = ev.clientY - startY;
        let x = start.x;
        let y = start.y;
        let w = start.w;
        let hPx = start.h;
        if (edge === "e" || edge === "se") w = start.w + dx;
        if (edge === "s" || edge === "se") hPx = start.h + dy;
        if (edge === "w") {
          const clampedW = Math.max(minW, start.w - dx);
          x = start.x + (start.w - clampedW);
          w = clampedW;
        }
        latest = clampFloatBox({ x, y, w, h: hPx }, minW, minH);
        opts.el.style.left = `${latest.x}px`;
        opts.el.style.top = `${latest.y}px`;
        opts.el.style.width = `${latest.w}px`;
        opts.el.style.height = `${latest.h}px`;
      };

      follow(e, rh, onMove, () => {
        opts.el.classList.remove("is-resizing");
        if (latest.x !== start.x || latest.y !== start.y || latest.w !== start.w || latest.h !== start.h) {
          opts.onCommit(latest);
        }
      });
    });
  }
}

function gridColumnCount(gridEl: HTMLElement | null): number {
  if (!gridEl) return 1;
  if (gridEl.classList.contains("dt-cols-1")) return 1;
  if (gridEl.classList.contains("dt-cols-2")) return 2;
  if (gridEl.classList.contains("dt-cols-3")) return 3;
  if (gridEl.classList.contains("dt-cols-4")) return 4;
  if (typeof window !== "undefined") {
    const tpl = window.getComputedStyle(gridEl).gridTemplateColumns;
    if (tpl && tpl !== "none") {
      const parts = tpl.trim().split(/\s+/).filter(Boolean);
      if (parts.length >= 1 && parts.length <= 8) return parts.length;
    }
  }
  if (gridEl.classList.contains("dt-n1")) return 1;
  if (gridEl.classList.contains("dt-n2") || gridEl.classList.contains("dt-n4")) return 2;
  if (gridEl.classList.contains("dt-n6")) return 3;
  if (gridEl.classList.contains("dt-n8")) return 4;
  return 2;
}

/** The page's own columns in px, where there are two or more. */
function columnsOf(gridEl: HTMLElement | null): number[] | null {
  if (!gridEl?.classList.contains("dt-grid")) return null;
  const px = window.getComputedStyle(gridEl).gridTemplateColumns.trim().split(/\s+/).map(Number.parseFloat);
  return px.length >= 2 && px.length <= 4 && px.every((x) => x > 0) ? px : null;
}

/** Draws the columns' widths by their shares; a page with none has equal ones. */
export function paintTracks(gridEl: HTMLElement, tracks: Record<number, number[]> | undefined): void {
  for (const n of [2, 3, 4]) {
    const t = tracks?.[n];
    if (t) gridEl.style.setProperty(`--dt-tracks-${n}`, t.map((x) => `minmax(0, ${x}fr)`).join(" "));
    else gridEl.style.removeProperty(`--dt-tracks-${n}`);
  }
}

/** How near another column's edge a tile's edge jumps to it. */
const SNAP = 40;

/** Where a tile's right edge goes when it is pulled by dx: the columns' widths, how many it spans, and its own width at the page's edge. */
export function pullEdge(px: number[], gap: number, at: number, span: number, width: number, dx: number): { px: number[]; span: number; widthPx?: number } {
  const n = px.length;
  const ends = px.map((_, i) => px.slice(0, i + 1).reduce((x, y) => x + y, 0) + gap * i);
  const e = Math.min(n, at + span) - 1;
  const to = ends[e] + dx;
  if (e < n - 1 && to > ends[e + 1] - SNAP) return { px, span: span + 1 };
  if (span > 1 && to < ends[e - 1] + SNAP) return { px, span: span - 1 };
  if (e === n - 1) {
    const all = ends[e] - (at ? ends[at - 1] + gap : 0);
    const w = Math.round(Math.max(Math.min(TILE_MIN_W, all), width + dx));
    return w < all - 2 ? { px, span, widthPx: w } : { px, span };
  }
  const least = (i: number) => Math.min(TILE_MIN_W, px[i]);
  const d = Math.max(least(e) - px[e], Math.min(px[e + 1] - least(e + 1), dx));
  return { px: px.map((x, i) => (i === e ? x + d : i === e + 1 ? x - d : x)), span };
}

export interface DockedTileResizeOpts {
  tileEl: HTMLElement;
  isFloating: () => boolean;
  getSize: () => TileSizePref | undefined;
  /** handle: what was dragged or double-clicked. */
  onCommit: (patch: Partial<TileSizePref>, handle: HTMLElement) => void;
  onReset: (handle: HTMLElement) => void;
  /** The widths of the page's columns, as shares; null puts them back. */
  onColumns?: (n: number, shares: number[] | null) => void;
}

/** The chart's height in a tile that was never resized: taller with one or two tiles. */
export function autoChartH(tileEl: HTMLElement): number {
  const c = tileEl.parentElement?.classList;
  return c && c.contains("dt-grid") && (c.contains("dt-n1") || c.contains("dt-n2")) ? 360 : 240;
}

/** What a tile's chart height sizes: in a narrow window the chart alone, as its drawing tools sit above it there. */
export function chartBox(tileEl: HTMLElement): HTMLElement | null {
  const narrow = typeof window.matchMedia === "function" && window.matchMedia("(max-width: 760px)").matches;
  return tileEl.querySelector<HTMLElement>(narrow ? ".dt-chart .cv-body > .chart" : ".dt-chart .cv-body");
}

export function wireDockedTileResize(opts: DockedTileResizeOpts): void {
  const edges: Array<"e" | "s" | "se"> = ["e", "s", "se"];
  for (const edge of edges) {
    const rh = h("div", {
      class: `dt-tile-rh dt-tile-rh-${edge}`,
      "aria-hidden": "true",
      title: "Drag to resize tile (double-click to reset)",
    });
    opts.tileEl.append(rh);
    wireTileEdge(rh, edge, opts);
  }
  const bar = opts.tileEl.querySelector<HTMLElement>(".dt-chart-bar");
  if (bar) wireTileEdge(bar, "s", opts);
}

function wireTileEdge(rh: HTMLElement, at: "e" | "s" | "se", opts: DockedTileResizeOpts): void {
  rh.addEventListener("dblclick", (e: MouseEvent) => {
    if (opts.isFloating()) return;
    e.preventDefault();
    e.stopPropagation();
    const own = at === "s" ? null : columnsOf(opts.tileEl.parentElement);
    if (own) opts.onColumns?.(own.length, null);
    opts.onReset(rh);
  });

  rh.addEventListener("pointerdown", (e: PointerEvent) => {
    // A big tile already has the whole width: only its height changes.
    const edge = opts.tileEl.classList.contains("dt-big") ? "s" : at;
    if (opts.isFloating() || !mayStart(e) || (at === "e" && edge !== at)) return;
    e.preventDefault();
    e.stopPropagation();
    const startX = e.clientX;
    const startY = e.clientY;
    const cur = opts.getSize() ?? {};
    const shownH = Math.round(chartBox(opts.tileEl)?.getBoundingClientRect().height ?? 0);
    const startChartH = shownH > 0 ? shownH : (cur.chartHeightPx ?? 240);
    const gridEl = opts.tileEl.parentElement;
    const cols = gridColumnCount(gridEl);
    const startRectW = opts.tileEl.getBoundingClientRect().width || 360;
    const gridW = gridEl?.getBoundingClientRect().width || startRectW * cols;
    const colW = cols > 0 ? gridW / cols : startRectW;
    const own = columnsOf(gridEl);
    const colGap = own && gridEl ? Number.parseFloat(window.getComputedStyle(gridEl).columnGap) || 0 : 0;
    const left = opts.tileEl.getBoundingClientRect().left - (gridEl?.getBoundingClientRect().left ?? 0);
    const place = own ? Math.max(0, own.findIndex((_, i) => left < own.slice(0, i + 1).reduce((x, y) => x + y, 0) + colGap * i)) : 0;
    let shares: number[] | null = null;
    const patch: Partial<TileSizePref> = {};
    let badge: HTMLElement | null = null;

    opts.tileEl.classList.add("is-resizing");
    capturePointer(rh, e.pointerId);

    const showBadge = (text: string) => {
      if (!badge) {
        badge = h("div", { class: "dt-resize-badge" }, text);
        opts.tileEl.append(badge);
      } else {
        badge.textContent = text;
      }
    };

    const onMove = (ev: PointerEvent) => {
      const dx = ev.clientX - startX;
      const dy = ev.clientY - startY;
      const parts: string[] = [];
      if (edge === "s" || edge === "se") {
        const nextH = Math.round(Math.max(TILE_MIN_CHART_H, Math.min(TILE_MAX_CHART_H, startChartH + dy)));
        patch.chartHeightPx = nextH;
        opts.tileEl.style.setProperty("--dt-tile-chart-h", `${nextH}px`);
        parts.push(`H ${nextH}px`);
      }
      if (edge === "e" || edge === "se") {
        const targetW = startRectW + dx;
        if (own && gridEl) {
          const to = pullEdge(own, colGap, place, Math.max(1, Math.min(own.length - place, cur.colSpan ?? 1)), startRectW, dx);
          const sum = to.px.reduce((x, y) => x + y, 0);
          shares = to.px === own ? null : to.px.map((x) => Number(((x / sum) * own.length).toFixed(4)));
          patch.colSpan = to.span;
          patch.widthPx = to.widthPx;
          paintTracks(gridEl, { [own.length]: shares ?? own.map((x) => (x / sum) * own.length) });
          opts.tileEl.style.gridColumn = to.span > 1 ? `span ${to.span}` : "";
          opts.tileEl.style.maxWidth = to.widthPx ? `${to.widthPx}px` : "";
          parts.push(to.span !== (cur.colSpan ?? 1) ? `${to.span} ${to.span === 1 ? "col" : "cols"}` : `W ${Math.round(opts.tileEl.getBoundingClientRect().width)}px`);
        } else if (cols >= 2) {
          const span = Math.max(1, Math.min(cols, Math.round(targetW / Math.max(120, colW))));
          patch.colSpan = span;
          opts.tileEl.style.gridColumn = span > 1 ? `span ${span}` : "";
          parts.push(`${span} ${span === 1 ? "col" : "cols"}`);
        } else {
          const maxW = Math.max(TILE_MIN_W, Math.min(TILE_MAX_W, Math.round(gridW || TILE_MAX_W)));
          const nextW = Math.round(Math.max(TILE_MIN_W, Math.min(maxW, targetW)));
          patch.widthPx = nextW;
          opts.tileEl.style.maxWidth = `${nextW}px`;
          parts.push(`W ${nextW}px`);
        }
      }
      if (parts.length) showBadge(parts.join(" · "));
    };

    follow(e, rh, onMove, () => {
      opts.tileEl.classList.remove("is-resizing");
      badge?.remove();
      badge = null;
      if (own && shares) opts.onColumns?.(own.length, shares);
      if (Object.keys(patch).length) opts.onCommit(patch, rh);
    });
  });
}

export interface DockedSplitterOpts {
  podEl: HTMLElement;
  dockEl: HTMLElement;
  splitterEl: HTMLElement;
  getSide: () => DockSide;
  getWidth: () => number;
  getHeight: () => number;
  onCommit: (patch: { widthPx?: number; heightPx?: number }) => void;
}

export function wireDockedSplitter(opts: DockedSplitterOpts): void {
  opts.splitterEl.addEventListener("pointerdown", (e: PointerEvent) => {
    if (!mayStart(e)) return;
    const side = opts.getSide();
    e.preventDefault();
    const startX = e.clientX;
    const startY = e.clientY;
    const startW = opts.getWidth();
    const startH = opts.getHeight();
    let nextW = startW;
    let nextH = startH;

    opts.podEl.classList.add("is-resizing");
    capturePointer(opts.splitterEl, e.pointerId);

    const onMove = (ev: PointerEvent) => {
      if (side === "bottom") {
        const dy = ev.clientY - startY;
        nextH = Math.round(Math.max(DOCK_MIN_H, Math.min(DOCK_MAX_H, startH - dy)));
        opts.podEl.style.setProperty("--dt-dock-h", `${nextH}px`);
        opts.dockEl.style.setProperty("--dt-dock-h", `${nextH}px`);
      } else {
        const dx = ev.clientX - startX;
        const delta = side === "left" ? dx : -dx;
        nextW = Math.round(Math.max(DOCK_MIN_W, Math.min(DOCK_MAX_W, startW + delta)));
        opts.podEl.style.setProperty("--dt-dock-w", `${nextW}px`);
        opts.dockEl.style.setProperty("--dt-dock-w", `${nextW}px`);
      }
    };

    follow(e, opts.splitterEl, onMove, () => {
      opts.podEl.classList.remove("is-resizing");
      if (side === "bottom" && nextH !== startH) opts.onCommit({ heightPx: nextH });
      else if (side !== "bottom" && nextW !== startW) opts.onCommit({ widthPx: nextW });
    });
  });
}

export function wireDockBottomResize(opts: {
  dockEl: HTMLElement;
  podEl: HTMLElement;
  isFloating: () => boolean;
  getHeight: () => number;
  onCommit: (heightPx: number) => void;
}): void {
  const rh = h("div", {
    class: "dt-dock-rh-s",
    "aria-hidden": "true",
    title: "Drag to resize Level 2 height",
  });
  opts.dockEl.append(rh);

  rh.addEventListener("pointerdown", (e: PointerEvent) => {
    if (opts.isFloating() || !mayStart(e)) return;
    e.preventDefault();
    e.stopPropagation();
    const startY = e.clientY;
    const startH = opts.getHeight();
    let nextH = startH;
    opts.dockEl.classList.add("is-resizing");
    capturePointer(rh, e.pointerId);

    const onMove = (ev: PointerEvent) => {
      nextH = Math.round(Math.max(DOCK_MIN_H, Math.min(DOCK_MAX_H, startH + (ev.clientY - startY))));
      opts.dockEl.style.setProperty("--dt-dock-h", `${nextH}px`);
      opts.podEl.style.setProperty("--dt-dock-h", `${nextH}px`);
    };

    follow(e, rh, onMove, () => {
      opts.dockEl.classList.remove("is-resizing");
      if (nextH !== startH) opts.onCommit(nextH);
    });
  });
}

const FLOATING = ".dt-tile.is-floating, .dt-dock.is-floating, .dt-pod.is-floating";

/** The drop target at a point, as it is seen there: one under a floating panel is not it. */
export function hitTestDrop(x: number, y: number, selfEl: HTMLElement, candidates: DropHit[]): DropHit | null {
  const apart = (el: HTMLElement) => el !== selfEl && !selfEl.contains(el) && !el.contains(selfEl);
  const under = (el: HTMLElement) => {
    const r = el.getBoundingClientRect();
    return r.width > 0 && r.height > 0 && x >= r.left && x <= r.right && y >= r.top && y <= r.bottom;
  };
  const layer = (el: HTMLElement) => {
    const f = el.closest<HTMLElement>(FLOATING);
    return f ? Number(f.style.zIndex) || 1 : 0;
  };
  let top = 0;
  for (const f of document.querySelectorAll<HTMLElement>(FLOATING)) if (apart(f) && under(f)) top = Math.max(top, layer(f));
  let best: DropHit | null = null;
  for (const c of candidates) {
    if (!apart(c.target) || !c.target.isConnected || layer(c.target) < top || !under(c.target)) continue;
    if (!best || layer(c.target) > layer(best.target)) best = c;
  }
  return best;
}
