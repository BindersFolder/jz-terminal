export interface Box {
  left: number;
  top: number;
  right: number;
  bottom: number;
}

export interface Placed {
  left: number;
  top: number;
  maxHeight: number | null;
  above: boolean;
}

export const TIP_GAP = 4;
export const TIP_MARGIN = 4;
export const TIP_MAX = 320;

export function intersect(a: Box, b: Box): Box {
  return { left: Math.max(a.left, b.left), top: Math.max(a.top, b.top), right: Math.min(a.right, b.right), bottom: Math.min(a.bottom, b.bottom) };
}

export function tipWidth(bounds: Box): number {
  return Math.max(0, Math.min(TIP_MAX, bounds.right - bounds.left - 2 * TIP_MARGIN));
}

export function placeTip(btn: Box, tip: { width: number; height: number }, bounds: Box): Placed {
  const m = TIP_MARGIN;
  const below = bounds.bottom - m - (btn.bottom + TIP_GAP);
  const above = btn.top - TIP_GAP - (bounds.top + m);
  let top: number;
  let maxHeight: number | null = null;
  let up = false;
  if (tip.height <= below) top = btn.bottom + TIP_GAP;
  else if (tip.height <= above) {
    top = btn.top - TIP_GAP - tip.height;
    up = true;
  } else if (above > below) {
    up = true;
    maxHeight = Math.max(0, above);
    top = bounds.top + m;
  } else {
    maxHeight = Math.max(0, below);
    top = btn.bottom + TIP_GAP;
  }
  let left = btn.right - tip.width;
  if (left < bounds.left + m) left = btn.left;
  if (left + tip.width > bounds.right - m) left = bounds.right - m - tip.width;
  if (left < bounds.left + m) left = bounds.left + m;
  return { left, top, maxHeight, above: up };
}
