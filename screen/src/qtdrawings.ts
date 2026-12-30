import type { Kind } from "./drawings/model";

export type JzExtKind =
  | "ray"
  | "extended"
  | "hray"
  | "vline"
  | "channel"
  | "fib"
  | "measure"
  | "long"
  | "short";

export type JzToolId =
  | "cursor"
  | "trend"
  | "ray"
  | "extended"
  | "hline"
  | "hray"
  | "vline"
  | "channel"
  | "rect"
  | "fib"
  | "measure"
  | "long"
  | "short"
  | "text";

export interface QtDrawPoint {
  time: number;
  price: number;
}

export interface QtDrawingItem {
  id: string;
  type: JzExtKind;
  points: QtDrawPoint[];
  color?: string;
  rr?: number;
  hidden?: boolean;
  text?: string;
}

export interface JzDrawToolDef {
  id: JzToolId;
  label: string;
  sr: string;
  tip: string;
  points: 0 | 1 | 2 | 3;
  serverKind?: Kind;
  svg: string;
}

export interface RenderableDrawing {
  key: string;
  type: Exclude<JzToolId, "cursor">;
  points: QtDrawPoint[];
  color?: string;
  rr?: number;
  text?: string;
  author?: string;
  selected?: boolean;
  draft?: boolean;
}

export interface DrawingCoordContext {
  timeToX: (utc: number) => number | null;
  priceToY: (price: number) => number | null;
  logicalOf: (utc: number) => number | null;
  formatPrice?: (price: number) => string;
}

export const FIB_LEVELS = [0, 0.236, 0.382, 0.5, 0.618, 0.786, 1, 1.618];

/** The levels whose words go first where not all of them fit. */
const FIB_FIRST = [0, 1, 0.5, 0.618, 0.382, 0.786, 0.236, 1.618];
const FIB_WORDS_PX = 14;

/** Which levels get their words, by the height of each line: those in view and not on another's. */
export function fibWords(ys: (number | null)[], height: number): boolean[] {
  const taken: number[] = [];
  const says = ys.map(() => false);
  for (const lv of FIB_FIRST) {
    const i = FIB_LEVELS.indexOf(lv);
    const y = ys[i];
    if (y === null || y === undefined || y < 0 || y > height || taken.some((t) => Math.abs(t - y) < FIB_WORDS_PX)) continue;
    taken.push(y);
    says[i] = true;
  }
  return says;
}
export const QT_DRAWINGS_KEY = "jz.qtdrawings.v1";
export const QT_DRAWINGS_EVENT = "jz-qtdrawings-changed";

export const JZ_DRAW_COLORS = [
  "#2962ff",
  "#ffb000",
  "#089981",
  "#f23645",
  "#d6a6ff",
  "#e6e6e6",
] as const;

export const JZ_DRAW_TOOLS: JzDrawToolDef[] = [
  {
    id: "cursor",
    label: "Cursor",
    sr: "Crosshair",
    tip: "Cursor (Select, Move & Resize)",
    points: 0,
    svg: '<path d="M5 3l14 7-6 2-2 6z"/>',
  },
  {
    id: "trend",
    label: "Trend line",
    sr: "Line",
    tip: "Trend line",
    points: 2,
    serverKind: "trendline",
    svg: '<path d="M4 19L20 5"/><circle cx="4" cy="19" r="1.6"/><circle cx="20" cy="5" r="1.6"/>',
  },
  {
    id: "ray",
    label: "Ray",
    sr: "Ray",
    tip: "Ray",
    points: 2,
    svg: '<path d="M4 19L21 4"/><circle cx="4" cy="19" r="1.6"/><circle cx="11" cy="13" r="1.6"/>',
  },
  {
    id: "extended",
    label: "Extended line",
    sr: "Extended line",
    tip: "Extended line",
    points: 2,
    svg: '<path d="M2 21L22 3"/><circle cx="8" cy="16" r="1.6"/><circle cx="16" cy="9" r="1.6"/>',
  },
  {
    id: "hline",
    label: "Horizontal line",
    sr: "Level",
    tip: "Horizontal line",
    points: 1,
    serverKind: "level",
    svg: '<path d="M3 12h18"/><circle cx="12" cy="12" r="1.6"/>',
  },
  {
    id: "hray",
    label: "Horizontal ray",
    sr: "Horizontal ray",
    tip: "Horizontal ray",
    points: 1,
    svg: '<path d="M8 12h13"/><circle cx="8" cy="12" r="1.6"/>',
  },
  {
    id: "vline",
    label: "Vertical line",
    sr: "Vertical line",
    tip: "Vertical line",
    points: 1,
    svg: '<path d="M12 3v18"/><circle cx="12" cy="12" r="1.6"/>',
  },
  {
    id: "channel",
    label: "Parallel channel",
    sr: "Parallel channel",
    tip: "Parallel channel (3 clicks)",
    points: 3,
    svg: '<path d="M3 15L15 5M9 21l12-10"/>',
  },
  {
    id: "rect",
    label: "Rectangle",
    sr: "Box",
    tip: "Rectangle",
    points: 2,
    serverKind: "box",
    svg: '<rect x="4" y="6" width="16" height="12" rx="1"/>',
  },
  {
    id: "fib",
    label: "Fib retracement",
    sr: "Fib retracement",
    tip: "Fib retracement",
    points: 2,
    svg: '<path d="M3 5h18M3 10h18M3 14h18M3 19h18" stroke-dasharray="2 2"/>',
  },
  {
    id: "measure",
    label: "Price range / measure",
    sr: "Ruler",
    tip: "Price range / measure",
    points: 2,
    svg: '<path d="M12 3v18M8 7l4-4 4 4M8 17l4 4 4-4"/>',
  },
  {
    id: "long",
    label: "Long position",
    sr: "Long position",
    tip: "Long position (R:R)",
    points: 2,
    svg: '<rect x="4" y="5" width="16" height="7" fill="currentColor" fill-opacity=".25"/><rect x="4" y="12" width="16" height="7"/>',
  },
  {
    id: "short",
    label: "Short position",
    sr: "Short position",
    tip: "Short position (R:R)",
    points: 2,
    svg: '<rect x="4" y="5" width="16" height="7"/><rect x="4" y="12" width="16" height="7" fill="currentColor" fill-opacity=".25"/>',
  },
  {
    id: "text",
    label: "Text note",
    sr: "Note",
    tip: "Text note",
    points: 1,
    serverKind: "note",
    svg: '<path d="M5 6h14M12 6v13"/>',
  },
];

export const JZ_TOOL_BY_ID: Record<JzToolId, JzDrawToolDef> = Object.fromEntries(
  JZ_DRAW_TOOLS.map((t) => [t.id, t]),
) as Record<JzToolId, JzDrawToolDef>;

export const JZ_UTIL_ICONS = {
  snap: '<path d="M6 4v8a6 6 0 0 0 12 0V4M6 8h3M15 8h3"/>',
  alert: '<path d="M6 16V11a6 6 0 1 1 12 0v5l2 2H4zM10 20h4"/>',
  hide: '<path d="M2 12s4-7 10-7 10 7 10 7-4 7-10 7S2 12 2 12z"/><circle cx="12" cy="12" r="3"/>',
  del: '<path d="M4 7h16M10 11v6M14 11v6M6 7l1 13h10l1-13M9 7V4h6v3"/>',
  clear: '<path d="M5 5l14 14M19 5L5 19"/>',
} as const;

export const JZ_RANGE_PRESETS: readonly (readonly [string, number, string | null])[] = [
  ["1H", 3600, "1m"],
  ["2H", 7200, "1m"],
  ["4H", 14400, "5m"],
  ["12H", 43200, "5m"],
  ["ALL", Infinity, null],
];

export function parseJzSpan(text: string): number | null {
  const m = /^(\d+(?:\.\d+)?)\s*(m|min|h|d|w|mo|M|y)$/i.exec(text.trim());
  if (!m) return null;
  const n = Number(m[1]);
  let u = m[2];
  if (u === "M" || u.toLowerCase() === "mo") u = "mo";
  else if (u.toLowerCase() === "min" || u === "m") u = "m";
  else u = u.toLowerCase();
  const sec: Record<string, number> = {
    m: 60,
    h: 3600,
    d: 86400,
    w: 7 * 86400,
    mo: 30 * 86400,
    y: 365 * 86400,
  };
  const unit = sec[u];
  if (!(n > 0) || !unit) return null;
  return n * unit;
}

export function constrain45(a: { x: number; y: number }, b: { x: number; y: number }) {
  const dx = b.x - a.x;
  const dy = b.y - a.y;
  const r = Math.hypot(dx, dy);
  if (!r) return { x: b.x, y: b.y, axis: null as "h" | "v" | null };
  const k = ((Math.round(Math.atan2(dy, dx) / (Math.PI / 4)) % 8) + 8) % 8;
  const ang = (k * Math.PI) / 4;
  return {
    x: a.x + r * Math.cos(ang),
    y: a.y + r * Math.sin(ang),
    axis: k % 4 === 0 ? ("h" as const) : k % 4 === 2 ? ("v" as const) : null,
  };
}

export function snapToOHLC(bar: { open: number; high: number; low: number; close: number }, price: number): number {
  return [bar.open, bar.high, bar.low, bar.close].reduce((best, v) =>
    Math.abs(v - price) < Math.abs(best - price) ? v : best,
  );
}

export function formatDrawPrice(v: number): string {
  if (!Number.isFinite(v)) return "";
  const abs = Math.abs(v);
  if (abs >= 1) return v.toFixed(2);
  if (abs >= 0.01) return v.toFixed(4);
  return v.toFixed(6);
}

export function barTimeToUtc(b: { time: string | number; utc?: number }): number {
  if (typeof b.utc === "number" && Number.isFinite(b.utc)) return b.utc;
  if (typeof b.time === "number" && Number.isFinite(b.time)) return b.time;
  const s = String(b.time ?? "").trim();
  if (/^\d{4}-\d{2}-\d{2}$/.test(s)) return Date.parse(s + "T00:00:00Z") / 1000;
  if (/^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}/.test(s)) {
    const normalized = s.length === 16 ? s + ":00Z" : s;
    const ms = Date.parse(normalized);
    if (Number.isFinite(ms)) return ms / 1000;
  }
  return NaN;
}

export function logicalOfUtc(times: readonly number[], utc: number, fallbackStep = 86400): number | null {
  const n = times.length;
  if (!n || !Number.isFinite(utc)) return null;
  const step = n > 1 && times[n - 1] > times[n - 2] ? times[n - 1] - times[n - 2] : Math.max(1, fallbackStep);
  if (utc <= times[0]) return (utc - times[0]) / step;
  if (utc >= times[n - 1]) return n - 1 + (utc - times[n - 1]) / step;
  let lo = 0;
  let hi = n - 1;
  while (hi - lo > 1) {
    const mid = (lo + hi) >> 1;
    if (times[mid] <= utc) lo = mid;
    else hi = mid;
  }
  const span = times[hi] - times[lo];
  return span > 0 ? lo + (utc - times[lo]) / span : lo;
}

export function utcOfLogical(times: readonly number[], logical: number, fallbackStep = 86400): number | null {
  const n = times.length;
  if (!n || !Number.isFinite(logical)) return null;
  const step = n > 1 && times[n - 1] > times[n - 2] ? times[n - 1] - times[n - 2] : Math.max(1, fallbackStep);
  if (logical <= 0) return times[0] + logical * step;
  if (logical >= n - 1) return times[n - 1] + (logical - (n - 1)) * step;
  const i = Math.floor(logical);
  const frac = logical - i;
  const span = times[i + 1] - times[i];
  return span > 0 ? times[i] + frac * span : times[i];
}

export function loadQtDrawings(symbol: string): QtDrawingItem[] {
  const sym = symbol.trim().toUpperCase();
  if (!sym) return [];
  try {
    const raw = localStorage.getItem(QT_DRAWINGS_KEY);
    if (!raw) return [];
    const map = JSON.parse(raw) as Record<string, QtDrawingItem[]>;
    return Array.isArray(map?.[sym]) ? map[sym] : [];
  } catch {
    return [];
  }
}

export function saveQtDrawings(symbol: string, items: QtDrawingItem[]) {
  const sym = symbol.trim().toUpperCase();
  if (!sym) return;
  try {
    const raw = localStorage.getItem(QT_DRAWINGS_KEY);
    const map: Record<string, QtDrawingItem[]> = raw ? (JSON.parse(raw) as Record<string, QtDrawingItem[]>) : {};
    map[sym] = items;
    localStorage.setItem(QT_DRAWINGS_KEY, JSON.stringify(map));
    if (typeof window !== "undefined") {
      window.dispatchEvent(new CustomEvent(QT_DRAWINGS_EVENT, { detail: { symbol: sym } }));
    }
  } catch {
  }
}

export function longShortLevels(d: Pick<RenderableDrawing, "type" | "points" | "rr">) {
  const [a, b] = d.points;
  const dir = d.type === "long" ? 1 : -1;
  const risk = Math.abs(a.price - b.price) || Math.max(0.01, a.price * 0.01);
  const rr = typeof d.rr === "number" && Number.isFinite(d.rr) && d.rr > 0 ? d.rr : 2;
  const stop = a.price - dir * risk;
  const target = a.price + dir * risk * rr;
  return { dir, risk, rr, stop, target };
}

const COLORS = {
  line: "#2962ff",
  other: "#d6a6ff",
  fib: "#787b86",
  up: "rgba(8,153,129,",
  down: "rgba(242,54,69,",
};

export function handleAtDrawing(
  d: RenderableDrawing,
  x: number,
  y: number,
  coord: DrawingCoordContext,
  radius = 9,
): number {
  const pts = d.points.map((p) => ({ x: coord.timeToX(p.time), y: coord.priceToY(p.price) }));
  for (let i = 0; i < pts.length; i++) {
    const px = pts[i].x;
    const py = pts[i].y;
    if (px === null || py === null) continue;
    if ((d.type === "long" || d.type === "short") && i === 1 && pts[0].x !== null && pts[0].y !== null) {
      const { stop } = longShortLevels(d);
      const ys = coord.priceToY(stop);
      if (ys !== null && Math.hypot(px - x, ys - y) <= radius) return 1;
      if (Math.hypot(px - x, py - y) <= radius) return 1;
      continue;
    }
    if (Math.hypot(px - x, py - y) <= radius) return i;
  }
  if ((d.type === "long" || d.type === "short") && d.points.length >= 2 && pts[0].x !== null && pts[1].x !== null) {
    const { target } = longShortLevels(d);
    const yt = coord.priceToY(target);
    const x1 = Math.min(pts[0].x, pts[1].x);
    const w = Math.max(Math.abs(pts[1].x - pts[0].x), 40);
    if (yt !== null && Math.hypot(x1 + w / 2 - x, yt - y) <= radius) return 2;
  }
  return -1;
}

export function hitTestDrawing(
  items: readonly RenderableDrawing[],
  x: number,
  y: number,
  coord: DrawingCoordContext,
  maxDist = 8,
): RenderableDrawing | null {
  let best: RenderableDrawing | null = null;
  let bestD = maxDist;
  const segDist = (p: { x: number; y: number }, q: { x: number; y: number }) => {
    const dx = q.x - p.x;
    const dy = q.y - p.y;
    const l2 = dx * dx + dy * dy;
    const t = l2 ? Math.max(0, Math.min(1, ((x - p.x) * dx + (y - p.y) * dy) / l2)) : 0;
    return Math.hypot(x - (p.x + t * dx), y - (p.y + t * dy));
  };
  const far = (p: { x: number; y: number }, q: { x: number; y: number }, both: boolean) => {
    const dx = q.x - p.x;
    const dy = q.y - p.y;
    const len = Math.hypot(dx, dy) || 1;
    return [
      both ? { x: p.x - (dx / len) * 1e5, y: p.y - (dy / len) * 1e5 } : p,
      { x: p.x + (dx / len) * 1e5, y: p.y + (dy / len) * 1e5 },
    ];
  };

  for (let idx = items.length - 1; idx >= 0; idx--) {
    const d = items[idx];
    const rawPts = d.points.map((p) => ({ x: coord.timeToX(p.time), y: coord.priceToY(p.price) }));
    if (rawPts.some((p) => p.x === null || p.y === null)) continue;
    const pts = rawPts as { x: number; y: number }[];
    const [a, b, c] = pts;
    let dist = Infinity;
    if (d.type === "hline") {
      dist = Math.abs(y - a.y);
    } else if (d.type === "hray") {
      dist = x >= a.x - 4 ? Math.abs(y - a.y) : Infinity;
    } else if (d.type === "vline") {
      dist = Math.abs(x - a.x);
    } else if (d.type === "text") {
      dist = x >= a.x - 6 && x <= a.x + Math.max(80, (d.text?.length ?? 4) * 8 + 16) && Math.abs(y - a.y) <= 14 ? 0 : Infinity;
    } else if ((d.type === "long" || d.type === "short") && b) {
      const { stop, target } = longShortLevels(d);
      const ys = coord.priceToY(stop);
      const yt = coord.priceToY(target);
      const x1 = Math.min(a.x, b.x);
      const w = Math.max(Math.abs(b.x - a.x), 40);
      const minY = Math.min(a.y, ys ?? a.y, yt ?? a.y) - 22;
      const maxY = Math.max(a.y, ys ?? a.y, yt ?? a.y) + 22;
      dist = x >= x1 - 6 && x <= x1 + w + 6 && y >= minY && y <= maxY ? 2 : Infinity;
    } else if ((d.type === "rect" || d.type === "fib" || d.type === "measure") && b) {
      const minX = Math.min(a.x, b.x) - 5;
      const maxX = Math.max(a.x, b.x) + 5;
      const minY = Math.min(a.y, b.y) - 22;
      const maxY = Math.max(a.y, b.y) + 22;
      dist = x >= minX && x <= maxX && y >= minY && y <= maxY ? 3 : Infinity;
    } else if (d.type === "channel" && b) {
      dist = segDist(a, b);
      if (c) {
        const off = c.y - (a.y + ((b.y - a.y) * (c.x - a.x)) / (b.x - a.x || 1));
        dist = Math.min(dist, segDist({ x: a.x, y: a.y + off }, { x: b.x, y: b.y + off }));
      }
    } else if (b) {
      const [p, q] = d.type === "ray" ? far(a, b, false) : d.type === "extended" ? far(a, b, true) : [a, b];
      dist = segDist(p, q);
    }
    if (dist < bestD) {
      bestD = dist;
      best = d;
    }
  }
  return best;
}

export class JzDrawingsPrimitive {
  private items: RenderableDrawing[] = [];
  private temp: RenderableDrawing | null = null;
  private snapPt: { x: number; y: number } | null = null;
  private requestUpdate: (() => void) | null = null;
  private readonly _view: any;

  constructor(private readonly coord: DrawingCoordContext) {
    this._view = {
      zOrder: () => "top",
      renderer: () => ({
        draw: (target: any) =>
          target.useMediaCoordinateSpace(
            ({ context, mediaSize }: { context: CanvasRenderingContext2D; mediaSize: { width: number; height: number } }) =>
              this.draw(context, mediaSize),
          ),
      }),
    };
  }

  attached({ requestUpdate }: { series: any; requestUpdate: () => void }) {
    this.requestUpdate = requestUpdate;
  }

  detached() {
    this.requestUpdate = null;
  }

  updateAllViews() {}

  paneViews() {
    return [this._view];
  }

  update() {
    this.requestUpdate?.();
  }

  setState(items: RenderableDrawing[], temp: RenderableDrawing | null, snapPt: { x: number; y: number } | null) {
    this.items = items;
    this.temp = temp;
    this.snapPt = snapPt;
    this.update();
  }

  draw(ctx: CanvasRenderingContext2D, size: { width: number; height: number }) {
    ctx.save();
    ctx.font = "11px -apple-system, Segoe UI, Roboto, sans-serif";
    const all = this.temp ? [...this.items, this.temp] : this.items;
    for (const d of all) {
      try {
        this.drawOne(ctx, size, d, Boolean(d.selected || d.draft));
      } catch {
      }
    }
    if (this.snapPt) {
      ctx.beginPath();
      ctx.strokeStyle = "#ffffff";
      ctx.lineWidth = 1.5;
      ctx.arc(this.snapPt.x, this.snapPt.y, 5, 0, Math.PI * 2);
      ctx.stroke();
    }
    ctx.restore();
  }

  private drawOne(
    ctx: CanvasRenderingContext2D,
    size: { width: number; height: number },
    d: RenderableDrawing,
    active: boolean,
  ) {
    const rawPts = d.points.map((p) => ({
      ...p,
      x: this.coord.timeToX(p.time),
      y: this.coord.priceToY(p.price),
    }));
    if (rawPts.some((p) => p.x === null || p.y === null)) return;
    const pts = rawPts as { time: number; price: number; x: number; y: number }[];
    const [a, b, c] = pts;
    const baseCol = d.author && d.author !== "jeszie" ? COLORS.other : d.color || COLORS.line;
    const fmt = (v: number) => (this.coord.formatPrice ? this.coord.formatPrice(v) : formatDrawPrice(v));

    ctx.strokeStyle = baseCol;
    ctx.fillStyle = baseCol;
    ctx.lineWidth = active ? 2 : 1.5;
    ctx.setLineDash(d.draft ? [4, 3] : []);

    const line = (x1: number, y1: number, x2: number, y2: number) => {
      ctx.beginPath();
      ctx.moveTo(x1, y1);
      ctx.lineTo(x2, y2);
      ctx.stroke();
    };
    const pill = (
      txt: string,
      x: number,
      y: number,
      align: CanvasTextAlign = "left",
      bg: string | null = null,
    ) => {
      const cy = Math.min(Math.max(y, 12), Math.max(12, size.height - 12));
      ctx.textAlign = align;
      ctx.textBaseline = "middle";
      if (bg) {
        const w = ctx.measureText(txt).width + 12;
        const rx = align === "center" ? x - w / 2 : align === "right" ? x - w : x;
        const ry = cy - 10;
        ctx.fillStyle = bg;
        ctx.beginPath();
        if (typeof (ctx as any).roundRect === "function") {
          (ctx as any).roundRect(rx, ry, w, 20, 4);
          ctx.fill();
        } else {
          ctx.fillRect(rx, ry, w, 20);
        }
        ctx.fillStyle = "#ffffff";
        ctx.fillText(txt, align === "center" ? x : align === "right" ? x - 6 : x + 6, cy);
        ctx.fillStyle = baseCol;
      } else {
        ctx.fillText(txt, x, cy);
      }
    };
    const extend = (p: { x: number; y: number }, q: { x: number; y: number }, both: boolean) => {
      const dx = q.x - p.x;
      const dy = q.y - p.y;
      if (dx === 0 && dy === 0) return [p, q];
      const far = 1e5;
      const len = Math.hypot(dx, dy);
      const e2 = { x: p.x + (dx / len) * far, y: p.y + (dy / len) * far };
      const e1 = both ? { x: p.x - (dx / len) * far, y: p.y - (dy / len) * far } : p;
      return [e1, e2];
    };

    const handleCoords: { x: number; y: number }[] = pts.map((p) => ({ x: p.x, y: p.y }));

    switch (d.type) {
      case "trend":
        if (b) line(a.x, a.y, b.x, b.y);
        break;
      case "ray":
        if (b) {
          const [p, q] = extend(a, b, false);
          line(p.x, p.y, q.x, q.y);
        }
        break;
      case "extended":
        if (b) {
          const [p, q] = extend(a, b, true);
          line(p.x, p.y, q.x, q.y);
        }
        break;
      case "hline":
        line(0, a.y, size.width, a.y);
        pill(d.text ? `${fmt(a.price)} · ${d.text}` : fmt(a.price), size.width - 6, a.y < 22 ? a.y + 13 : a.y - 11, "right");
        break;
      case "hray":
        line(a.x, a.y, size.width, a.y);
        pill(fmt(a.price), size.width - 6, a.y < 22 ? a.y + 13 : a.y - 11, "right");
        break;
      case "vline":
        line(a.x, 0, a.x, size.height);
        break;
      case "channel":
        if (b) {
          line(a.x, a.y, b.x, b.y);
          if (c) {
            const off = c.y - (a.y + ((b.y - a.y) * (c.x - a.x)) / (b.x - a.x || 1));
            line(a.x, a.y + off, b.x, b.y + off);
            ctx.save();
            ctx.globalAlpha = 0.08;
            ctx.beginPath();
            ctx.moveTo(a.x, a.y);
            ctx.lineTo(b.x, b.y);
            ctx.lineTo(b.x, b.y + off);
            ctx.lineTo(a.x, a.y + off);
            ctx.closePath();
            ctx.fill();
            ctx.restore();
          }
        }
        break;
      case "rect":
        if (b) {
          ctx.save();
          ctx.globalAlpha = 0.12;
          ctx.fillRect(a.x, a.y, b.x - a.x, b.y - a.y);
          ctx.restore();
          ctx.strokeRect(a.x, a.y, b.x - a.x, b.y - a.y);
        }
        break;
      case "fib":
        if (b) {
          const x1 = Math.min(a.x, b.x);
          const x2 = Math.max(a.x, b.x);
          ctx.strokeStyle = d.color || COLORS.fib;
          ctx.setLineDash([]);
          const prices = FIB_LEVELS.map((lv) => b.price + (a.price - b.price) * lv);
          const ys = prices.map((p) => this.coord.priceToY(p));
          const says = fibWords(ys, size.height);
          for (const [i, lv] of FIB_LEVELS.entries()) {
            const p = prices[i];
            const y = ys[i];
            if (y === null) continue;
            ctx.globalAlpha = lv === 0.5 || lv === 0.618 ? 1 : 0.72;
            line(x1, y, x2, y);
            ctx.globalAlpha = 1;
            ctx.fillStyle = d.color || "#b2b5be";
            if (says[i]) pill(`${lv} (${fmt(p)})`, x1 + 3, y - 8, "left");
          }
          ctx.setLineDash([3, 3]);
          line(a.x, a.y, b.x, b.y);
          ctx.setLineDash([]);
        }
        break;
      case "measure":
        if (b) {
          const up = b.price >= a.price;
          const tint = up ? COLORS.up : COLORS.down;
          ctx.fillStyle = tint + "0.16)";
          ctx.fillRect(a.x, a.y, b.x - a.x, b.y - a.y);
          ctx.strokeStyle = tint + "1)";
          ctx.setLineDash([]);
          line((a.x + b.x) / 2, a.y, (a.x + b.x) / 2, b.y);
          const la = this.coord.logicalOf(a.time) ?? 0;
          const lb = this.coord.logicalOf(b.time) ?? 0;
          const bars = Math.round(lb - la);
          const diff = b.price - a.price;
          const pct = a.price > 0 ? (diff / a.price) * 100 : 0;
          pill(
            `${diff >= 0 ? "+" : ""}${fmt(diff)} (${pct >= 0 ? "+" : ""}${pct.toFixed(2)}%)  ${bars} bars`,
            (a.x + b.x) / 2,
            b.y + (up ? -15 : 15),
            "center",
            tint + "0.95)",
          );
        }
        break;
      case "long":
      case "short":
        if (b) {
          const { dir, rr, stop, target } = longShortLevels(d);
          const ys = this.coord.priceToY(stop);
          const yt = this.coord.priceToY(target);
          if (ys === null || yt === null) break;
          const x1 = Math.min(a.x, b.x);
          const w = Math.max(Math.abs(b.x - a.x), 40);
          ctx.setLineDash([]);
          ctx.fillStyle = COLORS.up + "0.20)";
          ctx.fillRect(x1, a.y, w, yt - a.y);
          ctx.fillStyle = COLORS.down + "0.20)";
          ctx.fillRect(x1, a.y, w, ys - a.y);
          ctx.strokeStyle = "#9598a1";
          line(x1, a.y, x1 + w, a.y);
          const tgtPct = a.price > 0 ? (((target - a.price) / a.price) * 100 * dir).toFixed(2) : "0.00";
          const stpPct = a.price > 0 ? (((a.price - stop) / a.price) * 100 * dir).toFixed(2) : "0.00";
          pill(`Target ${fmt(target)} (${tgtPct}%)`, x1 + w / 2, yt + (dir > 0 ? -12 : 12), "center", COLORS.up + "0.95)");
          pill(`Stop ${fmt(stop)} (${stpPct}%)`, x1 + w / 2, ys + (dir > 0 ? 12 : -12), "center", COLORS.down + "0.95)");
          ctx.fillStyle = "#e0e3eb";
          pill(`Entry ${fmt(a.price)}  R:R ${rr.toFixed(1)}`, x1 + 4, a.y - 10, "left");
          handleCoords.splice(0, handleCoords.length, { x: a.x, y: a.y }, { x: b.x, y: ys }, { x: x1 + w / 2, y: yt });
        }
        break;
      case "text":
        ctx.font = "13px -apple-system, Segoe UI, Roboto, sans-serif";
        ctx.setLineDash([]);
        pill(d.text || "Note", a.x, a.y, "left", baseCol);
        break;
    }

    if (active) {
      ctx.setLineDash([]);
      ctx.fillStyle = "#ffffff";
      ctx.strokeStyle = baseCol;
      ctx.lineWidth = 1.6;
      for (const p of handleCoords) {
        ctx.beginPath();
        ctx.arc(p.x, p.y, 4.5, 0, Math.PI * 2);
        ctx.fill();
        ctx.stroke();
      }
    }
  }
}
