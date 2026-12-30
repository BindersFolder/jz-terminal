import { pos } from "./chartdata";
import type { Fresh } from "./freshquote";

export const TRACK_PRICE_KEY = "jz.ticket.trackPrice.v1";

export function loadTrackPrice(): boolean {
  try {
    return localStorage.getItem(TRACK_PRICE_KEY) === "1";
  } catch {
    return false;
  }
}

export function saveTrackPrice(on: boolean): void {
  try {
    localStorage.setItem(TRACK_PRICE_KEY, on ? "1" : "0");
  } catch {
    // ignore storage errors
  }
}

export function formatTrackPrice(px: number): string {
  return px < 1 ? px.toFixed(4) : px.toFixed(2);
}

export interface TrackedPrice {
  price: number;
  text: string;
  src: string;
}

function fromQuoteObj(q: any, side: "buy" | "sell"): TrackedPrice | null {
  if (!q || typeof q !== "object") return null;
  const px = (side === "sell" ? pos(q.bid) : pos(q.ask)) ?? pos(q.last) ?? pos(q.price);
  if (px === null) return null;
  return { price: px, text: formatTrackPrice(px), src: String(q.src ?? "live quote") };
}

export function pickTrackedQuote(
  f: Fresh | null,
  side: "buy" | "sell",
  fallback?: any,
  maxOldAgeS = 60,
): TrackedPrice | null {
  if (f && f.problem === undefined && Date.now() < f.until) {
    const got = fromQuoteObj(f.q, side);
    if (got) return got;
  }
  if (
    f &&
    f.problem !== undefined &&
    f.old &&
    typeof f.age === "number" &&
    Number.isFinite(f.age) &&
    f.age >= -5 &&
    f.age <= maxOldAgeS
  ) {
    const got = fromQuoteObj(f.old, side);
    if (got) return got;
  }
  return fromQuoteObj(fallback, side);
}
