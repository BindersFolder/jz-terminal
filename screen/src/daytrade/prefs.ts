export const DAYTRADE_PREFS_KEY = "daytrade.prefs.v1";

export type DaytradeCols = "auto" | 1 | 2 | 3 | 4;
export type DaytradeChartH = 200 | 260 | 340 | 440;
export type DockColor = "blue" | "amber" | "green" | "violet";
export type DockSide = "right" | "left" | "bottom";

export interface FloatBox {
  floating: boolean;
  x: number;
  y: number;
  w: number;
  h: number;
}

export interface TileSizePref {
  colSpan?: number;
  chartHeightPx?: number;
  widthPx?: number;
}

export const DOCK_COLORS: DockColor[] = ["blue", "amber", "green", "violet"];
export const DEFAULT_ADJACENT = ["SPY", "QQQ", "NVDA", "TSLA", "GLD"];

export const DOCK_MIN_W = 200;
export const DOCK_MAX_W = 760;
export const DOCK_DEFAULT_W = 320;
export const DOCK_MIN_H = 180;
export const DOCK_MAX_H = 920;
export const DOCK_DEFAULT_H = 460;
export const TILE_MIN_CHART_H = 120;
export const TILE_MAX_CHART_H = 1600;
export const TILE_MIN_W = 260;
export const TILE_MAX_W = 1600;
export const FLOAT_MIN_W = 240;
export const FLOAT_MIN_H = 220;

export interface DaytradeDock {
  id: string;
  name: string;
  color: DockColor;
  tiles: number[];
  activeTile: number;
  adjacent: string[];
  collapsed: boolean;
  side: DockSide;
  widthPx: number;
  heightPx: number;
  dockFloat: FloatBox;
  podFloat: FloatBox;
}

export interface DaytradePrefs {
  columns: DaytradeCols;
  chartHeight: DaytradeChartH | null;
  showNewsPins: boolean;
  showDrawTools: boolean;
  showRanges: boolean;
  showIndStrip: boolean;
  showOrderBox: boolean;
  docks: DaytradeDock[];
  nextDockSeq: number;
  tileOrder: number[];
  tileSizes: Record<number, TileSizePref>;
  tileFloats: Record<number, FloatBox>;
  /** The columns' widths as shares, by how many columns there are, once a tile's edge was dragged. */
  tracks?: Record<number, number[]>;
  /** The tile whose chart fills the window, or null. */
  bigTile: number | null;
}

const VALID_COLS = new Set<DaytradeCols>(["auto", 1, 2, 3, 4]);
const VALID_HEIGHTS = new Set<DaytradeChartH>([200, 260, 340, 440]);
const VALID_SIDES = new Set<DockSide>(["right", "left", "bottom"]);
const SYM_CLEAN_RE = /^[A-Z][A-Z0-9.\-]{0,11}$/;

function clampNum(v: unknown, lo: number, hi: number, fallback: number): number {
  const n = typeof v === "number" ? v : NaN;
  if (!Number.isFinite(n)) return fallback;
  return Math.round(Math.max(lo, Math.min(hi, n)));
}

export function defaultDockFloat(idx = 0): FloatBox {
  return { floating: false, x: 48 + (idx % 5) * 28, y: 88 + (idx % 5) * 24, w: 380, h: 520 };
}

export function defaultPodFloat(idx = 0): FloatBox {
  return { floating: false, x: 32 + (idx % 4) * 24, y: 76 + (idx % 4) * 20, w: 1080, h: 640 };
}

export function defaultTileFloat(idx = 0): FloatBox {
  return { floating: false, x: 56 + (idx % 6) * 28, y: 96 + (idx % 6) * 24, w: 640, h: 720 };
}

function sanitizeFloatBox(raw: unknown, fallback: FloatBox): FloatBox {
  if (!raw || typeof raw !== "object") return { ...fallback };
  const r = raw as Partial<FloatBox>;
  return {
    floating: r.floating === true,
    x: clampNum(r.x, -4000, 8000, fallback.x),
    y: clampNum(r.y, 0, 6000, fallback.y),
    w: clampNum(r.w, FLOAT_MIN_W, 4000, fallback.w),
    h: clampNum(r.h, FLOAT_MIN_H, 3000, fallback.h),
  };
}

function sanitizeTileSize(raw: unknown): TileSizePref | null {
  if (!raw || typeof raw !== "object") return null;
  const r = raw as Partial<TileSizePref>;
  const out: TileSizePref = {};
  if (typeof r.colSpan === "number" && Number.isFinite(r.colSpan)) {
    out.colSpan = Math.round(Math.max(1, Math.min(4, r.colSpan)));
  }
  if (typeof r.chartHeightPx === "number" && Number.isFinite(r.chartHeightPx)) {
    out.chartHeightPx = Math.round(Math.max(TILE_MIN_CHART_H, Math.min(TILE_MAX_CHART_H, r.chartHeightPx)));
  }
  if (typeof r.widthPx === "number" && Number.isFinite(r.widthPx)) {
    out.widthPx = Math.round(Math.max(TILE_MIN_W, Math.min(TILE_MAX_W, r.widthPx)));
  }
  return Object.keys(out).length ? out : null;
}

export function defaultDaytradePrefs(): DaytradePrefs {
  return {
    columns: "auto",
    chartHeight: null,
    showNewsPins: true,
    showDrawTools: true,
    showRanges: true,
    showIndStrip: true,
    showOrderBox: true,
    docks: [],
    nextDockSeq: 1,
    tileOrder: [],
    tileSizes: {},
    tileFloats: {},
    bigTile: null,
  };
}

function cleanSym(raw: unknown): string | null {
  if (typeof raw !== "string") return null;
  const s = raw.trim().toUpperCase();
  return SYM_CLEAN_RE.test(s) ? s : null;
}

export function loadDaytradePrefs(): DaytradePrefs {
  const def = defaultDaytradePrefs();
  try {
    const raw = JSON.parse(localStorage.getItem(DAYTRADE_PREFS_KEY) ?? "null");
    if (!raw || typeof raw !== "object") return def;
    const cols: DaytradeCols = VALID_COLS.has(raw.columns) ? raw.columns : "auto";
    const chartHeight: DaytradeChartH | null = VALID_HEIGHTS.has(raw.chartHeight) ? raw.chartHeight : null;
    const claimed = new Set<number>();
    const docks: DaytradeDock[] = [];
    if (Array.isArray(raw.docks)) {
      for (const d of raw.docks.slice(0, 8)) {
        if (!d || typeof d.id !== "string" || !d.id.trim()) continue;
        const tiles: number[] = [];
        if (Array.isArray(d.tiles)) {
          for (const t of d.tiles) {
            if (Number.isInteger(t) && t >= 0 && t < 8 && !claimed.has(t)) {
              claimed.add(t);
              tiles.push(t);
            }
          }
        }
        tiles.sort((a, b) => a - b);
        const adjacent: string[] = [];
        if (Array.isArray(d.adjacent)) {
          for (const x of d.adjacent) {
            const s = cleanSym(x);
            if (s && !adjacent.includes(s)) adjacent.push(s);
            if (adjacent.length >= 20) break;
          }
        }
        const activeTile = Number.isInteger(d.activeTile) && tiles.includes(d.activeTile) ? d.activeTile : (tiles[0] ?? 0);
        const color: DockColor = DOCK_COLORS.includes(d.color) ? d.color : DOCK_COLORS[docks.length % DOCK_COLORS.length];
        const side: DockSide = VALID_SIDES.has(d.side) ? d.side : "right";
        const idx = docks.length;
        docks.push({
          id: d.id,
          name: typeof d.name === "string" && d.name.trim() ? d.name.trim().slice(0, 32) : `Group ${String.fromCharCode(65 + idx)}`,
          color,
          tiles,
          activeTile,
          adjacent,
          collapsed: d.collapsed === true,
          side,
          widthPx: clampNum(d.widthPx, DOCK_MIN_W, DOCK_MAX_W, DOCK_DEFAULT_W),
          heightPx: clampNum(d.heightPx, DOCK_MIN_H, DOCK_MAX_H, DOCK_DEFAULT_H),
          dockFloat: sanitizeFloatBox(d.dockFloat, defaultDockFloat(idx)),
          podFloat: sanitizeFloatBox(d.podFloat, defaultPodFloat(idx)),
        });
      }
    }
    const tileOrder: number[] = [];
    if (Array.isArray(raw.tileOrder)) {
      for (const n of raw.tileOrder) {
        if (Number.isInteger(n) && n >= 0 && n < 8 && !tileOrder.includes(n)) {
          tileOrder.push(n);
        }
      }
    }
    const tileSizes: Record<number, TileSizePref> = {};
    if (raw.tileSizes && typeof raw.tileSizes === "object") {
      for (const [k, v] of Object.entries(raw.tileSizes)) {
        const i = Number(k);
        if (!Number.isInteger(i) || i < 0 || i >= 8) continue;
        const clean = sanitizeTileSize(v);
        if (clean) tileSizes[i] = clean;
      }
    }
    const tileFloats: Record<number, FloatBox> = {};
    if (raw.tileFloats && typeof raw.tileFloats === "object") {
      for (const [k, v] of Object.entries(raw.tileFloats)) {
        const i = Number(k);
        if (!Number.isInteger(i) || i < 0 || i >= 8) continue;
        tileFloats[i] = sanitizeFloatBox(v, defaultTileFloat(i));
      }
    }
    const seq = Number.isInteger(raw.nextDockSeq) && raw.nextDockSeq >= 1 ? raw.nextDockSeq : docks.length + 1;
    return {
      columns: cols,
      chartHeight,
      showNewsPins: raw.showNewsPins !== false,
      showDrawTools: raw.showDrawTools !== false,
      showRanges: raw.showRanges !== false,
      showIndStrip: raw.showIndStrip !== false,
      showOrderBox: raw.showOrderBox !== false,
      docks,
      nextDockSeq: Math.max(seq, docks.length + 1),
      tileOrder,
      tileSizes,
      tileFloats,
      ...(sanitizeTracks(raw.tracks) ? { tracks: sanitizeTracks(raw.tracks) } : {}),
      bigTile: Number.isInteger(raw.bigTile) && raw.bigTile >= 0 && raw.bigTile < 8 ? raw.bigTile : null,
    };
  } catch {
    return def;
  }
}

export function saveDaytradePrefs(prefs: DaytradePrefs): void {
  try {
    localStorage.setItem(DAYTRADE_PREFS_KEY, JSON.stringify(prefs));
  } catch {
    // browser storage unavailable
  }
}

export function resetDaytradePrefs(): DaytradePrefs {
  const def = defaultDaytradePrefs();
  try {
    localStorage.removeItem(DAYTRADE_PREFS_KEY);
  } catch {
    // ignore
  }
  return def;
}

function makeDock(seq: number, name: string, color: DockColor, tiles: number[], idx: number): DaytradeDock {
  return {
    id: `dock-${seq}`,
    name,
    color,
    tiles,
    activeTile: tiles[0] ?? 0,
    adjacent: [...DEFAULT_ADJACENT],
    collapsed: false,
    side: "right",
    widthPx: DOCK_DEFAULT_W,
    heightPx: DOCK_DEFAULT_H,
    dockFloat: defaultDockFloat(idx),
    podFloat: defaultPodFloat(idx),
  };
}

export function addDock(prefs: DaytradePrefs, layoutCount: number): DaytradePrefs {
  const assigned = new Set(prefs.docks.flatMap((d) => d.tiles));
  const unassigned: number[] = [];
  for (let i = 0; i < layoutCount; i++) {
    if (!assigned.has(i)) unassigned.push(i);
  }
  const tiles = unassigned.length
    ? unassigned.slice(0, Math.min(4, unassigned.length))
    : Array.from({ length: Math.min(4, layoutCount) }, (_, i) => i).filter((i) => !assigned.has(i));
  let seq = prefs.nextDockSeq;
  const ids = new Set(prefs.docks.map((d) => d.id));
  while (ids.has(`dock-${seq}`)) seq++;
  const color = DOCK_COLORS[prefs.docks.length % DOCK_COLORS.length];
  const label = `Group ${String.fromCharCode(65 + (prefs.docks.length % 26))}`;
  const dock = makeDock(seq, label, color, tiles, prefs.docks.length);
  return { ...prefs, docks: [...prefs.docks, dock], nextDockSeq: seq + 1 };
}

/** 1-click "1 L2 / 3–4 Tiles" preset scaled to the current Daytrade tile count. */
export function applyPodPreset(prefs: DaytradePrefs, layoutCount: number): DaytradePrefs {
  let seq = prefs.nextDockSeq;
  const ids = new Set(prefs.docks.map((d) => d.id));
  const nextDock = (name: string, color: DockColor, tiles: number[], idx: number): DaytradeDock => {
    while (ids.has(`dock-${seq}`)) seq++;
    ids.add(`dock-${seq}`);
    return makeDock(seq++, name, color, tiles, idx);
  };
  let docks: DaytradeDock[];
  if (layoutCount <= 4) {
    docks = [nextDock("Group A", "blue", Array.from({ length: layoutCount }, (_, i) => i), 0)];
  } else if (layoutCount === 6) {
    docks = [nextDock("Group A", "blue", [0, 1, 2], 0), nextDock("Group B", "amber", [3, 4, 5], 1)];
  } else {
    docks = [nextDock("Group A", "blue", [0, 1, 2, 3], 0), nextDock("Group B", "amber", [4, 5, 6, 7].filter((i) => i < layoutCount), 1)];
  }
  return { ...prefs, docks, nextDockSeq: seq };
}

export function removeDock(prefs: DaytradePrefs, dockId: string): DaytradePrefs {
  return { ...prefs, docks: prefs.docks.filter((d) => d.id !== dockId) };
}

export function toggleDockCollapsed(prefs: DaytradePrefs, dockId: string): DaytradePrefs {
  return { ...prefs, docks: prefs.docks.map((d) => (d.id === dockId ? { ...d, collapsed: !d.collapsed } : d)) };
}

export function renameDock(prefs: DaytradePrefs, dockId: string, name: string): DaytradePrefs {
  const clean = name.trim().slice(0, 32);
  if (!clean) return prefs;
  return { ...prefs, docks: prefs.docks.map((d) => (d.id === dockId ? { ...d, name: clean } : d)) };
}

/** Locks/unlocks tileIdx to dockId; enforces that each tile belongs to at most one dock. */
export function toggleDockTile(prefs: DaytradePrefs, dockId: string, tileIdx: number): DaytradePrefs {
  const target = prefs.docks.find((d) => d.id === dockId);
  if (!target) return prefs;
  const alreadyIn = target.tiles.includes(tileIdx);
  return {
    ...prefs,
    docks: prefs.docks.map((d) => {
      if (d.id === dockId) {
        const tiles = alreadyIn
          ? d.tiles.filter((i) => i !== tileIdx)
          : [...d.tiles, tileIdx].sort((a, b) => a - b);
        const activeTile = tiles.includes(d.activeTile) ? d.activeTile : (tiles[0] ?? 0);
        return { ...d, tiles, activeTile };
      }
      if (!alreadyIn && d.tiles.includes(tileIdx)) {
        const tiles = d.tiles.filter((i) => i !== tileIdx);
        const activeTile = tiles.includes(d.activeTile) ? d.activeTile : (tiles[0] ?? 0);
        return { ...d, tiles, activeTile };
      }
      return d;
    }),
  };
}

export function setDockActiveTile(prefs: DaytradePrefs, dockId: string, tileIdx: number): DaytradePrefs {
  return {
    ...prefs,
    docks: prefs.docks.map((d) =>
      d.id === dockId && d.tiles.includes(tileIdx) ? { ...d, activeTile: tileIdx } : d,
    ),
  };
}

export function addAdjacentTicker(prefs: DaytradePrefs, dockId: string, raw: string): DaytradePrefs {
  const sym = cleanSym(raw);
  if (!sym) return prefs;
  return {
    ...prefs,
    docks: prefs.docks.map((d) => {
      if (d.id !== dockId || d.adjacent.includes(sym) || d.adjacent.length >= 20) return d;
      return { ...d, adjacent: [...d.adjacent, sym] };
    }),
  };
}

export function removeAdjacentTicker(prefs: DaytradePrefs, dockId: string, sym: string): DaytradePrefs {
  const up = sym.trim().toUpperCase();
  return {
    ...prefs,
    docks: prefs.docks.map((d) =>
      d.id === dockId ? { ...d, adjacent: d.adjacent.filter((s) => s !== up) } : d,
    ),
  };
}

export function dockForTile(prefs: DaytradePrefs, tileIdx: number): DaytradeDock | null {
  return prefs.docks.find((d) => d.tiles.includes(tileIdx)) ?? null;
}

export function orderedTileIndices(prefs: DaytradePrefs, layoutCount: number): number[] {
  const out: number[] = [];
  for (const idx of prefs.tileOrder) {
    if (Number.isInteger(idx) && idx >= 0 && idx < layoutCount && !out.includes(idx)) {
      out.push(idx);
    }
  }
  for (let i = 0; i < layoutCount; i++) {
    if (!out.includes(i)) out.push(i);
  }
  return out;
}

export function setDockSide(prefs: DaytradePrefs, dockId: string, side: DockSide): DaytradePrefs {
  if (!VALID_SIDES.has(side)) return prefs;
  return {
    ...prefs,
    docks: prefs.docks.map((d) => (d.id === dockId ? { ...d, side } : d)),
  };
}

export function resizeDock(
  prefs: DaytradePrefs,
  dockId: string,
  patch: { widthPx?: number; heightPx?: number },
): DaytradePrefs {
  return {
    ...prefs,
    docks: prefs.docks.map((d) => {
      if (d.id !== dockId) return d;
      return {
        ...d,
        widthPx: patch.widthPx !== undefined ? clampNum(patch.widthPx, DOCK_MIN_W, DOCK_MAX_W, d.widthPx) : d.widthPx,
        heightPx: patch.heightPx !== undefined ? clampNum(patch.heightPx, DOCK_MIN_H, DOCK_MAX_H, d.heightPx) : d.heightPx,
      };
    }),
  };
}

export function setDockFloat(prefs: DaytradePrefs, dockId: string, patch: Partial<FloatBox>): DaytradePrefs {
  return {
    ...prefs,
    docks: prefs.docks.map((d) =>
      d.id === dockId ? { ...d, dockFloat: sanitizeFloatBox({ ...d.dockFloat, ...patch }, d.dockFloat) } : d,
    ),
  };
}

export function setPodFloat(prefs: DaytradePrefs, dockId: string, patch: Partial<FloatBox>): DaytradePrefs {
  return {
    ...prefs,
    docks: prefs.docks.map((d) =>
      d.id === dockId ? { ...d, podFloat: sanitizeFloatBox({ ...d.podFloat, ...patch }, d.podFloat) } : d,
    ),
  };
}

export function moveDock(prefs: DaytradePrefs, dockId: string, delta: -1 | 1): DaytradePrefs {
  const idx = prefs.docks.findIndex((d) => d.id === dockId);
  const nextIdx = idx + delta;
  if (idx < 0 || nextIdx < 0 || nextIdx >= prefs.docks.length) return prefs;
  const docks = [...prefs.docks];
  const [item] = docks.splice(idx, 1);
  docks.splice(nextIdx, 0, item);
  return { ...prefs, docks };
}

export function assignTileToDock(prefs: DaytradePrefs, tileIdx: number, dockId: string | null): DaytradePrefs {
  if (!Number.isInteger(tileIdx) || tileIdx < 0 || tileIdx >= 8) return prefs;
  if (dockId !== null && !prefs.docks.some((d) => d.id === dockId)) return prefs;
  const docks = prefs.docks.map((d) => {
    if (d.id === dockId) {
      const tiles = d.tiles.includes(tileIdx) ? d.tiles : [...d.tiles, tileIdx].sort((a, b) => a - b);
      const activeTile = tiles.includes(d.activeTile) ? d.activeTile : tileIdx;
      return { ...d, tiles, activeTile };
    }
    if (!d.tiles.includes(tileIdx)) return d;
    const tiles = d.tiles.filter((i) => i !== tileIdx);
    const activeTile = tiles.includes(d.activeTile) ? d.activeTile : (tiles[0] ?? 0);
    return { ...d, tiles, activeTile };
  });
  const tileFloats =
    dockId !== null && prefs.tileFloats[tileIdx]?.floating
      ? { ...prefs.tileFloats, [tileIdx]: { ...prefs.tileFloats[tileIdx], floating: false } }
      : prefs.tileFloats;
  return { ...prefs, docks, tileFloats };
}

export function groupTilesTogether(prefs: DaytradePrefs, sourceTileIdx: number, targetTileIdx: number): DaytradePrefs {
  if (sourceTileIdx === targetTileIdx) return prefs;
  if (sourceTileIdx < 0 || sourceTileIdx >= 8 || targetTileIdx < 0 || targetTileIdx >= 8) return prefs;
  const targetDock = dockForTile(prefs, targetTileIdx);
  if (targetDock) {
    return assignTileToDock(prefs, sourceTileIdx, targetDock.id);
  }
  const clearedDocks = prefs.docks.map((d) => {
    if (!d.tiles.includes(sourceTileIdx)) return d;
    const tiles = d.tiles.filter((i) => i !== sourceTileIdx);
    const activeTile = tiles.includes(d.activeTile) ? d.activeTile : (tiles[0] ?? 0);
    return { ...d, tiles, activeTile };
  });
  let seq = prefs.nextDockSeq;
  const ids = new Set(clearedDocks.map((d) => d.id));
  while (ids.has(`dock-${seq}`)) seq++;
  const tiles = [targetTileIdx, sourceTileIdx].sort((a, b) => a - b);
  const color = DOCK_COLORS[clearedDocks.length % DOCK_COLORS.length];
  const label = `Group ${String.fromCharCode(65 + (clearedDocks.length % 26))}`;
  const dock: DaytradeDock = {
    ...makeDock(seq, label, color, tiles, clearedDocks.length),
    activeTile: targetTileIdx,
  };
  const tileFloats = { ...prefs.tileFloats };
  if (tileFloats[sourceTileIdx]?.floating) {
    tileFloats[sourceTileIdx] = { ...tileFloats[sourceTileIdx], floating: false };
  }
  return { ...prefs, docks: [...clearedDocks, dock], nextDockSeq: seq + 1, tileFloats };
}

function sanitizeTracks(raw: unknown): Record<number, number[]> | undefined {
  const out: Record<number, number[]> = {};
  if (raw && typeof raw === "object")
    for (const n of [2, 3, 4]) {
      const a = (raw as Record<string, unknown>)[n];
      if (Array.isArray(a) && a.length === n && a.every((x) => typeof x === "number" && x > 0.1 && x < n)) out[n] = [...a];
    }
  return Object.keys(out).length ? out : undefined;
}

/** null puts that many columns back to one width each. */
export function setTracks(prefs: DaytradePrefs, n: number, shares: number[] | null): DaytradePrefs {
  const { tracks, ...rest } = prefs;
  const all: Record<number, unknown> = { ...tracks, [n]: shares };
  const next = sanitizeTracks(all);
  return next ? { ...rest, tracks: next } : rest;
}

export function setTileSize(
  prefs: DaytradePrefs,
  tileIdx: number,
  patch: Partial<TileSizePref> | null,
): DaytradePrefs {
  if (!Number.isInteger(tileIdx) || tileIdx < 0 || tileIdx >= 8) return prefs;
  const tileSizes = { ...prefs.tileSizes };
  if (patch === null) {
    delete tileSizes[tileIdx];
    return { ...prefs, tileSizes };
  }
  const merged = sanitizeTileSize({ ...(tileSizes[tileIdx] ?? {}), ...patch });
  if (merged) tileSizes[tileIdx] = merged;
  else delete tileSizes[tileIdx];
  return { ...prefs, tileSizes };
}

export function setTileFloat(prefs: DaytradePrefs, tileIdx: number, patch: Partial<FloatBox>): DaytradePrefs {
  if (!Number.isInteger(tileIdx) || tileIdx < 0 || tileIdx >= 8) return prefs;
  const cur = prefs.tileFloats[tileIdx] ?? defaultTileFloat(tileIdx);
  const next = sanitizeFloatBox({ ...cur, ...patch }, cur);
  return { ...prefs, tileFloats: { ...prefs.tileFloats, [tileIdx]: next } };
}

export function setBigTile(prefs: DaytradePrefs, tileIdx: number | null): DaytradePrefs {
  const ok = tileIdx !== null && Number.isInteger(tileIdx) && tileIdx >= 0 && tileIdx < 8;
  return { ...prefs, bigTile: ok ? tileIdx : null };
}

export function moveTileOrder(
  prefs: DaytradePrefs,
  tileIdx: number,
  delta: -1 | 1,
  layoutCount: number,
): DaytradePrefs {
  const order = orderedTileIndices(prefs, layoutCount);
  const pos = order.indexOf(tileIdx);
  const nextPos = pos + delta;
  if (pos < 0 || nextPos < 0 || nextPos >= order.length) return prefs;
  const next = [...order];
  const [item] = next.splice(pos, 1);
  next.splice(nextPos, 0, item);
  return { ...prefs, tileOrder: next };
}

export function reorderTile(
  prefs: DaytradePrefs,
  fromIdx: number,
  toIdx: number,
  layoutCount: number,
): DaytradePrefs {
  if (fromIdx === toIdx) return prefs;
  const order = orderedTileIndices(prefs, layoutCount);
  const fromPos = order.indexOf(fromIdx);
  const toPos = order.indexOf(toIdx);
  if (fromPos < 0 || toPos < 0) return prefs;
  const next = [...order];
  const [item] = next.splice(fromPos, 1);
  next.splice(toPos, 0, item);
  return { ...prefs, tileOrder: next };
}

/** Two tiles change places; the others stay where they are. */
export function swapTiles(prefs: DaytradePrefs, a: number, b: number, layoutCount: number): DaytradePrefs {
  const next = orderedTileIndices(prefs, layoutCount);
  const at = next.indexOf(a);
  const to = next.indexOf(b);
  if (a === b || at < 0 || to < 0) return prefs;
  [next[at], next[to]] = [next[to], next[at]];
  return { ...prefs, tileOrder: next };
}

/** Two groups change places; the others stay where they are. */
export function swapDocks(prefs: DaytradePrefs, a: string, b: string): DaytradePrefs {
  const docks = [...prefs.docks];
  const at = docks.findIndex((d) => d.id === a);
  const to = docks.findIndex((d) => d.id === b);
  if (at === to || at < 0 || to < 0) return prefs;
  [docks[at], docks[to]] = [docks[to], docks[at]];
  return { ...prefs, docks };
}

export function dockAllFloating(prefs: DaytradePrefs): DaytradePrefs {
  const docks = prefs.docks.map((d) => ({
    ...d,
    dockFloat: d.dockFloat.floating ? { ...d.dockFloat, floating: false } : d.dockFloat,
    podFloat: d.podFloat.floating ? { ...d.podFloat, floating: false } : d.podFloat,
  }));
  const tileFloats: Record<number, FloatBox> = {};
  for (const [k, v] of Object.entries(prefs.tileFloats)) {
    const i = Number(k);
    tileFloats[i] = v.floating ? { ...v, floating: false } : v;
  }
  return { ...prefs, docks, tileFloats };
}

export function countFloating(prefs: DaytradePrefs, layoutCount: number): number {
  let n = 0;
  for (const d of prefs.docks) {
    if (d.dockFloat.floating) n++;
    if (d.podFloat.floating) n++;
  }
  for (let i = 0; i < layoutCount; i++) {
    if (prefs.tileFloats[i]?.floating) n++;
  }
  return n;
}
