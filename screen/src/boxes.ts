/** The boxes of Day trade and of a stock's own window: each has its own place and size, and none covers another. */
import { REGISTRY, cleanState, copyDoc, readLayout, splitAreaInDoc, type Area, type LayoutDoc, type PanelType } from "./layouts";

export interface Box {
  x: number;
  y: number;
  w: number;
  h: number;
}
export type Boxes = Record<string, Box>;
export interface Room {
  w: number;
  h: number;
}
/** The boxes that move together with this one, itself among them. */
export type Together = (id: string) => string[];

export const DAY_TRADE = "DAY TRADE";
export const STOCK = "STOCK";
/** The built-in layouts made of such boxes. */
export const BOXED: readonly string[] = [DAY_TRADE, STOCK];

export const GAP = 12;
/** One stock's part of the page is no smaller than this: the next goes under it instead. */
const SET_W = 620;
const SET_H = 780;
const SNAP = 14;
const LEAST: Partial<Record<PanelType, [number, number]>> = { chart: [320, 220], trade: [300, 420] };

export function least(a: Pick<Area, "tabs">): [number, number] {
  const each = a.tabs.map((t) => LEAST[t.panel] ?? [REGISTRY[t.panel].minW, REGISTRY[t.panel].minH]);
  return [Math.max(120, ...each.map((x) => x[0])), Math.max(90, ...each.map((x) => x[1]))];
}

const clone = (b: Boxes): Boxes => Object.fromEntries(Object.entries(b).map(([k, v]) => [k, { ...v }]));
const overlaps = (a: Box, b: Box) =>
  a.x < b.x + b.w + GAP - 1 && b.x < a.x + a.w + GAP - 1 && a.y < b.y + b.h + GAP - 1 && b.y < a.y + a.h + GAP - 1;
const holds = (b: Box, x: number, y: number) => x >= b.x && x < b.x + b.w && y >= b.y && y < b.y + b.h;

export function apartNow(b: Boxes): boolean {
  const all = Object.values(b);
  return all.every((x, i) => all.slice(i + 1).every((y) => !overlaps(x, y)));
}

function bounds(b: Boxes, ids: string[]): Box {
  const all = ids.map((i) => b[i]);
  const x = Math.min(...all.map((a) => a.x));
  const y = Math.min(...all.map((a) => a.y));
  return { x, y, w: Math.max(...all.map((a) => a.x + a.w)) - x, h: Math.max(...all.map((a) => a.y + a.h)) - y };
}

/** Moves what is in the way of `roots` right or down, with what moves together with it. False when that found no end. */
function push(out: Boxes, roots: string[], axis: "x" | "y", together: Together): boolean {
  const still = new Set(roots);
  const queue = [...roots];
  const size = axis === "x" ? "w" : "h";
  for (let n = 0; queue.length; n++) {
    if (n > 2000) return false;
    const id = queue.shift()!;
    for (const k of Object.keys(out)) {
      if (k === id || still.has(k) || !overlaps(out[id], out[k])) continue;
      const by = out[id][axis] + out[id][size] + GAP - out[k][axis];
      if (by <= 0) continue;
      const set = together(k);
      for (const i of set.some((s) => still.has(s) || s === id) ? [k] : set) {
        out[i][axis] += by;
        queue.push(i);
      }
    }
  }
  return true;
}

const alone: Together = (id) => [id];
/** `push`, one box at a time when whole sets got in each other's way. */
function make(from: Boxes, roots: string[], axis: "x" | "y", together: Together): Boxes {
  const out = clone(from);
  if (push(out, roots, axis, together) && apartNow(out)) return out;
  const single = clone(from);
  push(single, roots, axis, alone);
  return single;
}

/** No box under its least size, none over another: of the two, the one with the shortest way right or down goes. */
export function tidy(b: Boxes, d: LayoutDoc): Boxes {
  const out = clone(b);
  for (const a of d.areas) {
    const x = out[a.id];
    if (!x) continue;
    const [w, h] = least(a);
    Object.assign(x, { x: Math.max(0, Math.round(x.x)), y: Math.max(0, Math.round(x.y)), w: Math.max(w, Math.round(x.w)), h: Math.max(h, Math.round(x.h)) });
  }
  for (let n = 0; n < 400 && !apartNow(out); n++) {
    const order = Object.values(out).sort((p, q) => p.y - q.y || p.x - q.x);
    for (let i = 0; i < order.length; i++)
      for (let j = i + 1; j < order.length; j++) {
        const [p, q] = [order[i], order[j]];
        if (!overlaps(p, q)) continue;
        const ways = [
          { by: p.x + p.w + GAP - q.x, go: q, on: "x" as const },
          { by: p.y + p.h + GAP - q.y, go: q, on: "y" as const },
          { by: q.x + q.w + GAP - p.x, go: p, on: "x" as const },
          { by: q.y + q.h + GAP - p.y, go: p, on: "y" as const },
        ];
        const way = ways.reduce((a, b) => (b.by < a.by ? b : a));
        way.go[way.on] += way.by;
      }
  }
  return out;
}

function tracksPx(tracks: string[], total: number): { at: number; px: number }[] {
  const px = tracks.map((t) => (t.endsWith("px") ? Number.parseFloat(t) : 0));
  const fr = tracks.map((t) => (t.endsWith("fr") ? Number.parseFloat(t) : 0));
  const free = Math.max(0, total - GAP * (tracks.length - 1) - px.reduce((a, b) => a + b, 0));
  const sum = fr.reduce((a, b) => a + b, 0) || 1;
  let at = 0;
  return tracks.map((_, i) => {
    const one = { at, px: px[i] + (free * fr[i]) / sum };
    at += one.px + GAP;
    return one;
  });
}

/** Where the boxes stand before a person moved any: the layout's own columns, with the stocks under each other in a narrow window. */
export function seed(d: LayoutDoc, room: Room, together: Together): Boxes {
  const high = Math.max(room.h, SET_H);
  const cols = tracksPx(d.cols, room.w);
  const rows = tracksPx(d.rows, high);
  const out: Boxes = {};
  for (const a of d.areas) {
    const [c, c2, r, r2] = [cols[a.col - 1], cols[a.col + a.colSpan - 2], rows[a.row - 1], rows[a.row + a.rowSpan - 2]];
    out[a.id] = { x: c.at, y: r.at, w: c2.at + c2.px - c.at, h: r2.at + r2.px - r.at };
  }
  const sets: string[][] = [];
  for (const a of d.areas) if (!sets.some((s) => s.includes(a.id))) sets.push(together(a.id));
  const beside = Math.max(1, Math.floor((room.w + GAP) / (SET_W + GAP)));
  if (sets.length > beside) {
    const wide = (room.w - GAP * (beside - 1)) / beside;
    sets.forEach((ids, i) => {
      const was = bounds(out, ids);
      const k = wide / was.w;
      for (const id of ids) {
        const b = out[id];
        out[id] = { x: (i % beside) * (wide + GAP) + (b.x - was.x) * k, y: Math.floor(i / beside) * (high + GAP) + b.y - was.y, w: b.w * k, h: b.h };
      }
    });
  }
  return tidy(out, d);
}

/** The boxes a wider one pushed past the window's right edge, narrower in the room that is left; null when that is too little. */
function squeeze(from: Boxes, to: Boxes, d: LayoutDoc, id: string, room: Room): Boxes | null {
  const start = to[id].x + to[id].w + GAP;
  const moved = Object.keys(to).filter((k) => k !== id && to[k].x !== from[k].x);
  if (!moved.length || start > room.w || moved.some((k) => to[k].x < start - 1)) return null;
  const by = (room.w + GAP - start) / (Math.max(...moved.map((k) => to[k].x + to[k].w)) + GAP - start);
  const out = clone(to);
  for (const k of moved) {
    const [left, right] = [to[k].x, to[k].x + to[k].w + GAP].map((x) => Math.round(start + (x - start) * by));
    Object.assign(out[k], { x: left, w: right - left - GAP });
    const area = d.areas.find((a) => a.id === k);
    if (!area || out[k].w < least(area)[0]) return null;
  }
  return apartNow(out) ? out : null;
}

/** One box another size by its edge or corner; what is in the way moves, and keeps its size unless the window has no room for it. */
export function grow(from: Boxes, d: LayoutDoc, id: string, dx: number, dy: number, together: Together, room?: Room): Boxes {
  const area = d.areas.find((a) => a.id === id);
  if (!area || !from[id]) return from;
  const [w, h] = least(area);
  let out = clone(from);
  if (dx) {
    const wide = (by: number): Boxes | null => {
      const to = clone(from);
      to[id].w = Math.max(w, Math.round(from[id].w + by));
      const made = by > 0 ? make(to, [id], "x", together) : to;
      if (!room || by <= 0 || Object.keys(made).every((k) => across(made[k], room) || !across(from[k], room))) return made;
      return squeeze(from, made, d, id, room);
    };
    let best = wide(dx);
    // Too wide for the window: as wide as it can be.
    for (let n = 0, can = 0, not = dx, full = best; !full && n < 12; n++) {
      const by = (can + not) / 2;
      const one = wide(by);
      if (one) [best, can] = [one, by];
      else not = by;
    }
    out = best ?? out;
  }
  if (dy) {
    out[id].h = Math.max(h, Math.round(from[id].h + dy));
    if (dy > 0) out = make(out, [id], "y", together);
  }
  return apartNow(out) ? out : from;
}

const nearest = (at: number, to: number[]) => to.reduce((best, x) => (Math.abs(x - at) < Math.abs(best - at) ? x : best), Number.POSITIVE_INFINITY);
const snap = (at: number, to: number[]) => {
  const x = nearest(at, to);
  return Math.abs(x - at) <= SNAP ? x : at;
};

const across = (b: Box, room: Room) => b.x + b.w <= room.w + 2;
const inside = (b: Box, room: Room) => across(b, room) && b.y + b.h <= room.h + 2;
/** What was in the window and got pushed out of it, or a stock's boxes pushed apart, goes to the free place in it nearest to where it was; with none large enough, under the others, never past the right edge. */
function keepIn(from: Boxes, to: Boxes, ids: string[], room: Room, together: Together): Boxes {
  const out = clone(to);
  const done = new Set(ids);
  for (const k of Object.keys(out)) {
    if (done.has(k)) continue;
    const set = together(k).filter((i) => !done.has(i));
    for (const i of set) done.add(i);
    const [was, now] = [bounds(from, set), bounds(out, set)];
    if (!across(was, room)) continue;
    const whole = set.every((i) => Math.abs(out[i].x - now.x - from[i].x + was.x) < 1 && Math.abs(out[i].y - now.y - from[i].y + was.y) < 1);
    if (whole && (inside(now, room) || (across(now, room) && !inside(was, room)))) continue;
    const rest = Object.keys(out).filter((i) => !set.includes(i));
    const moved = (x: number, y: number) => set.map((i) => ({ ...from[i], x: from[i].x - was.x + x, y: from[i].y - was.y + y }));
    const xs = [0, was.x, ...rest.map((i) => out[i].x + out[i].w + GAP)];
    const ys = [0, was.y, ...rest.map((i) => out[i].y + out[i].h + GAP)];
    const far = (b: Box) => Math.abs(b.x - was.x) + Math.abs(b.y - was.y);
    const free = xs
      .flatMap((x) => ys.map((y) => ({ ...was, x, y })))
      .filter((b) => across(b, room) && moved(b.x, b.y).every((m) => rest.every((i) => !overlaps(m, out[i]))))
      .sort((a, b) => Number(inside(b, room)) - Number(inside(a, room)) || far(a) - far(b));
    if (free[0]) moved(free[0].x, free[0].y).forEach((b, n) => (out[set[n]] = b));
  }
  return out;
}

/** An empty strip across the whole page this high is closed: nothing is left far below an empty screen. */
const STRIP = 100;
function closeStrips(b: Boxes): Boxes {
  const out = clone(b);
  let [low, up] = [0, 0];
  for (const x of Object.values(out).sort((p, q) => p.y - q.y)) {
    const start = low ? low + GAP : 0;
    if (x.y - up - start >= STRIP) up = x.y - start;
    x.y -= up;
    low = Math.max(low, x.y + x.h);
  }
  return out;
}

function dropped(from: Boxes, d: LayoutDoc, ids: string[], dx: number, dy: number, at: { x: number; y: number }, together: Together, room: Room): Boxes {
  const out = clone(from);
  const mine = bounds(from, ids);
  const rest = Object.keys(from).filter((k) => !ids.includes(k));
  const under = rest.find((k) => holds(from[k], at.x, at.y));
  const shift = (set: string[], x: number, y: number) => set.forEach((i) => ((out[i].x += x), (out[i].y += y)));
  if (under) {
    const set = together(under).filter((i) => !ids.includes(i));
    const theirs = bounds(from, set);
    const beside = Math.abs(theirs.x + theirs.w / 2 - mine.x - mine.w / 2) >= Math.abs(theirs.y + theirs.h / 2 - mine.y - mine.h / 2);
    const [p, s] = beside ? (["x", "w"] as const) : (["y", "h"] as const);
    const start = Math.min(mine[p], theirs[p]);
    const end = Math.max(mine[p] + mine[s], theirs[p] + theirs[s]);
    // The span of the two stays, so what is around them does too.
    const mineTo = { x: theirs.x, y: theirs.y, [p]: mine[p] < theirs[p] ? end - mine[s] : start };
    const theirsTo = { x: mine.x, y: mine.y, [p]: mine[p] < theirs[p] ? start : end - theirs[s] };
    // A wide one in the place of a narrow one begins further left, not past the window's edge.
    const fit = (x: number, w: number, was: Box) => (was.x + was.w <= room.w + 2 ? Math.max(0, Math.min(x, room.w - w)) : x);
    shift(ids, fit(mineTo.x, mine.w, mine) - mine.x, mineTo.y - mine.y);
    shift(set, fit(theirsTo.x, theirs.w, theirs) - theirs.x, theirsTo.y - theirs.y);
  } else {
    const xs = [0, ...rest.flatMap((k) => [from[k].x, from[k].x + from[k].w + GAP, from[k].x + from[k].w - mine.w, from[k].x - GAP - mine.w])];
    const ys = [0, ...rest.flatMap((k) => [from[k].y, from[k].y + from[k].h + GAP, from[k].y + from[k].h - mine.h, from[k].y - GAP - mine.h])];
    const most = across(mine, room) ? Math.max(0, room.w - mine.w) : Number.POSITIVE_INFINITY;
    let y = Math.max(0, Math.round(snap(mine.y + dy, ys)));
    // Let go with less than half of it under the window's edge: it is meant to be in the window.
    const under = y + mine.h - room.h;
    if (inside(mine, room) && under > 0 && under < mine.h / 2) y = Math.max(0, room.h - mine.h);
    shift(ids, Math.min(most, Math.max(0, Math.round(snap(mine.x + dx, xs)))) - mine.x, y - mine.y);
  }
  if (apartNow(out)) return out;
  const pushed = keepIn(from, make(out, ids, Math.abs(dx) >= Math.abs(dy) ? "x" : "y", together), ids, room, together);
  if (apartNow(pushed)) return pushed;
  const last = keepIn(from, tidy(pushed, d), ids, room, together);
  return apartNow(last) ? last : from;
}

/** The boxes `ids` let go at another place. On another box they trade places with it, or with its set. */
export function drop(from: Boxes, d: LayoutDoc, ids: string[], dx: number, dy: number, at: { x: number; y: number }, together: Together, room: Room): Boxes {
  const others = Object.keys(from).filter((k) => !ids.includes(k));
  const out = (b: Boxes) => others.filter((k) => !inside(b[k], room)).length;
  let best = closeStrips(dropped(from, d, ids, dx, dy, at, together, room));
  if (out(best) <= out(from)) return best;
  // One that was in the window went out of it: trade places with the nearest one instead.
  const mine = bounds(from, ids);
  const sets: string[][] = [];
  for (const k of others) if (!sets.some((s) => s.includes(k))) sets.push(together(k).filter((i) => !ids.includes(i)));
  const far = (s: string[]) => {
    const b = bounds(from, s);
    return Math.hypot(b.x + b.w / 2 - mine.x - dx - mine.w / 2, b.y + b.h / 2 - mine.y - dy - mine.h / 2);
  };
  for (const s of sets.sort((a, b) => far(a) - far(b))) {
    const b = from[s[0]];
    const to = closeStrips(dropped(from, d, ids, dx, dy, { x: b.x + b.w / 2, y: b.y + b.h / 2 }, together, room));
    if (out(to) < out(best)) best = to;
    if (out(best) <= out(from)) break;
  }
  return best;
}

/** A new box beside or under an opened one, in that one's room; with too little of it, on a line of its own under it. */
export function halve(from: Boxes, d: LayoutDoc, id: string, added: string, together: Together): Boxes {
  const [a, b] = [id, added].map((i) => d.areas.find((x) => x.id === i));
  const was = from[id];
  if (!a || !b || !was) return from;
  const [aw, ah] = least(a);
  const [bw, bh] = least(b);
  const out = clone(from);
  if (was.w >= aw + bw + GAP) {
    const w = Math.max(aw, Math.min(was.w - GAP - bw, Math.floor((was.w - GAP) / 2)));
    out[id].w = w;
    out[added] = { x: was.x + w + GAP, y: was.y, w: was.w - GAP - w, h: was.h };
    return out;
  }
  if (was.h >= ah + bh + GAP) {
    const h = Math.max(ah, Math.min(was.h - GAP - bh, Math.floor((was.h - GAP) / 2)));
    out[id].h = h;
    out[added] = { x: was.x, y: was.y + h + GAP, w: was.w, h: was.h - GAP - h };
    return out;
  }
  out[added] = { x: was.x, y: was.y + was.h + GAP, w: Math.max(was.w, bw), h: Math.max(bh, 260) };
  const made = make(out, [added], "y", together);
  return apartNow(made) ? made : tidy(made, d);
}

const part = (n: number, of: number) => Math.round((n / of) * 1e5) / 1e5;
/** Kept as parts of the window, each box with the gap beside it, so another size has the same picture with the same gaps. */
export const toShares = (b: Boxes, room: Room): Boxes =>
  Object.fromEntries(Object.entries(b).map(([k, v]) => [k, { x: part(v.x, room.w + GAP), y: part(v.y, room.h + GAP), w: part(v.w + GAP, room.w + GAP), h: part(v.h + GAP, room.h + GAP) }]));

export function fromShares(s: Boxes, d: LayoutDoc, room: Room): Boxes {
  const out: Boxes = {};
  for (const a of d.areas) {
    const v = s[a.id];
    if (!v) continue;
    const [left, right] = [v.x, v.x + v.w].map((n) => Math.round(n * (room.w + GAP)));
    const [top, low] = [v.y, v.y + v.h].map((n) => Math.round(n * (room.h + GAP)));
    out[a.id] = { x: left, y: top, w: right - left - GAP, h: low - top - GAP };
  }
  const missing = d.areas.filter((a) => !out[a.id]);
  for (const a of missing) {
    const low = Math.max(0, ...Object.values(out).map((b) => b.y + b.h + GAP));
    const [w, h] = least(a);
    out[a.id] = { x: 0, y: low, w: Math.max(w, 480), h: Math.max(h, 260) };
  }
  return closeStrips(tidy(out, d));
}

/** `full`: the one box that has the whole page; `open`: the chart with its order box open, as high as that needs. */
export function boxCss(b: Boxes, from: number, full: string | null = null, open: string | null = null): string {
  const lines = Object.entries(b).map(([id, v]) => {
    const at = `  .ws-grid.ws-boxed > [data-area="${id}"]`;
    if (id === full) return `${at} { left: 0; top: 0; width: 100%; height: 100%; }`;
    if (id === open) return `${at} { left: ${v.x}px; top: ${v.y}px; width: ${Math.max(v.w, 620)}px; height: auto; min-height: ${v.h}px; z-index: 8; }`;
    return `${at} { left: ${v.x}px; top: ${v.y}px; width: ${v.w}px; height: ${v.h}px; }`;
  });
  return `@media (min-width: ${from}px) {\n${lines.join("\n")}\n}`;
}

/** The charts one stock's part has beside its first, as an address names them: "1Y.1D,5Y.1W". */
export function withCharts(d: LayoutDoc, words: string | null): LayoutDoc {
  const out = copyDoc(d);
  let at = out.areas[0].id;
  for (const w of (words ?? "").split(",").slice(0, 4)) {
    const [range, size] = w.split(".");
    const state = cleanState("chart", { range, size });
    if (!state.size) continue;
    const made = splitAreaInDoc(out, at, at === out.areas[0].id ? "right" : "bottom", { panel: "chart", link: out.areas[0].link, state });
    if (!made.ok) break;
    at = made.area.id;
  }
  return out;
}

const KEY = "ws.boxes.v1";
export interface Kept {
  doc: LayoutDoc;
  boxes: Boxes | null;
  /** Each box moves alone, not with its stock's others. */
  apart?: boolean;
}

function all(): Record<string, any> {
  try {
    const v = JSON.parse(localStorage.getItem(KEY) ?? "{}");
    return v && typeof v === "object" && !Array.isArray(v) ? v : {};
  } catch {
    return {};
  }
}

const good = (v: any): v is Box => !!v && [v.x, v.y, v.w, v.h].every((n) => typeof n === "number" && Number.isFinite(n) && n >= 0 && n <= 50);

export function readKept(name: string): Kept | null {
  const v = all()[name];
  const r = v ? readLayout(v.doc) : null;
  if (!r?.ok) return null;
  const b = v.boxes;
  // Until December 28 a box let go on another could throw the rest past the window's edge: such places are not used again.
  const past = (x: any) => (name === DAY_TRADE ? x?.x + x?.w > 1.01 : x?.x >= 1);
  const thrown = !(v.v >= (name === DAY_TRADE ? 4 : 2)) && Object.values(b ?? {}).some(past);
  if (thrown && name === DAY_TRADE) return null;
  const boxes = b && typeof b === "object" && !thrown && r.doc.areas.every((a) => good(b[a.id])) ? (Object.fromEntries(r.doc.areas.map((a) => [a.id, { ...b[a.id] }])) as Boxes) : null;
  return { doc: r.doc, boxes, ...(v.apart === true ? { apart: true } : {}) };
}

/** A linked box has its color's stock, so none is written with it. */
export function writeKept(name: string, k: Kept | null) {
  const v = all();
  if (!k) delete v[name];
  else {
    const doc = JSON.parse(JSON.stringify(k.doc)) as LayoutDoc;
    for (const a of doc.areas) for (const t of a.tabs) if (t.link !== "none") delete t.state.symbol;
    v[name] = { v: 4, doc, boxes: k.boxes, ...(k.apart ? { apart: true } : {}) };
  }
  try {
    localStorage.setItem(KEY, JSON.stringify(v));
  } catch {
    // Kept until the page is left.
  }
}
