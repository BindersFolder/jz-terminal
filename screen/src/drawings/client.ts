import { get, post, errorOf } from "../api";
import { TIMEFRAME, type Draft, type Drawing, type Overlay, type Point } from "./model";

export type Result<T> = { ok: true; value: T } | { ok: false; error: string };

export interface DrawingsAnswer {
  symbol: string;
  timeframe: string;
  cap: number;
  total?: number;
  drawings: Drawing[];
  overlays: Overlay[];
  src: string;
}

export async function loadDrawings(symbol: string, timeframe = TIMEFRAME): Promise<Result<DrawingsAnswer>> {
  const r = await get<DrawingsAnswer>(`/api/drawings?symbol=${encodeURIComponent(symbol)}&timeframe=${encodeURIComponent(timeframe)}`);
  const err = errorOf(r);
  if (err) return { ok: false, error: err };
  const d = r.data ?? ({} as DrawingsAnswer);
  return {
    ok: true,
    value: {
      symbol: d.symbol ?? symbol,
      timeframe: d.timeframe ?? timeframe,
      total: d.total,
      cap: typeof d.cap === "number" ? d.cap : 100,
      drawings: Array.isArray(d.drawings) ? d.drawings : [],
      overlays: Array.isArray(d.overlays) ? d.overlays : [],
      src: d.src ?? "",
    },
  };
}

function one(r: { status: number; data: any }): Result<Drawing> {
  const err = errorOf(r);
  if (err) return { ok: false, error: err };
  if (!r.data?.drawing) return { ok: false, error: "The server's answer had no drawing in it." };
  return { ok: true, value: r.data.drawing as Drawing };
}

export async function createDrawing(symbol: string, d: Draft, timeframe = TIMEFRAME): Promise<Result<Drawing>> {
  return one(await post(`/api/drawings`, { symbol, timeframe, kind: d.kind, points: d.points, text: d.text }));
}

export async function updateDrawing(id: number, change: { points: Point[]; text: string }): Promise<Result<Drawing>> {
  return one(await post(`/api/drawings/${id}`, { points: change.points, text: change.text }));
}

export async function hideDrawing(id: number, hidden: boolean): Promise<Result<Drawing>> {
  return one(await post(`/api/drawings/${id}/hide`, { hidden }));
}

export async function deleteDrawing(id: number): Promise<Result<number>> {
  const r = await post(`/api/drawings/${id}/delete`, {});
  const err = errorOf(r);
  if (err) return { ok: false, error: err };
  return { ok: true, value: id };
}
