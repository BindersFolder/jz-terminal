export const MAIN_MIN_SHARE = 0.56;
export const SUB_MAX_SHARE = 0.24;
export const SUB_MIN_SHARE = 0.08;

function defaultSubShare(subCount: number, subIndex: number): number {
  if (subCount <= 1) return 0.2;
  if (subCount === 2) return subIndex === 0 ? 0.16 : 0.18;
  if (subCount === 3) return 0.14;
  return (1 - MAIN_MIN_SHARE) / subCount;
}

/**
 * Compute stretch-factor shares for `[mainPane, ...subPanes]`.
 * Guarantees `shares[0] >= MAIN_MIN_SHARE` (0.56) and every sub-pane `<= SUB_MAX_SHARE` (0.24)
 * so volume and indicator panes can never dwarf the price chart.
 */
export function computePaneShares(subCount: number, savedRatios?: readonly (number | undefined)[]): number[] {
  if (subCount <= 0) return [1];
  const subBudget = 1 - MAIN_MIN_SHARE;
  const subs: number[] = [];
  for (let i = 0; i < subCount; i++) {
    const raw = savedRatios?.[i];
    const base =
      typeof raw === "number" && Number.isFinite(raw) && raw > 0 && raw < 1
        ? raw
        : defaultSubShare(subCount, i);
    subs.push(Math.min(SUB_MAX_SHARE, Math.max(SUB_MIN_SHARE, base)));
  }
  const sumSubs = subs.reduce((a, b) => a + b, 0);
  if (sumSubs > subBudget) {
    const scale = subBudget / sumSubs;
    for (let i = 0; i < subs.length; i++) {
      subs[i] = Math.min(SUB_MAX_SHARE, subs[i] * scale);
    }
  }
  const finalSubSum = subs.reduce((a, b) => a + b, 0);
  const mainShare = Math.max(MAIN_MIN_SHARE, 1 - finalSubSum);
  return [mainShare, ...subs];
}

export interface PaneLike {
  getHeight?: () => number;
  setHeight?: (h: number) => void;
  setStretchFactor?: (f: number) => void;
  getSeries?: () => unknown[];
}

export interface ChartWithPanesLike {
  panes?: () => PaneLike[];
  removePane?: (index: number) => void;
}

/**
 * Capture sub-pane height shares from a healthy layout.
 * Refuses corrupted layouts where the main price pane was crushed below 45% of total height.
 */
export function capturePaneRatios(chart: ChartWithPanesLike | null | undefined): number[] {
  const panes = chart?.panes?.();
  if (!Array.isArray(panes) || panes.length <= 1) return [];
  const heights = panes.map((p) => p?.getHeight?.());
  if (heights.some((h) => typeof h !== "number" || !Number.isFinite(h) || h < 0)) return [];
  const nums = heights as number[];
  const total = nums.reduce((a, b) => a + b, 0);
  if (!Number.isFinite(total) || total < 120) return [];
  if (nums[0] / total < 0.45) return [];
  return nums.slice(1).map((h) => Math.min(SUB_MAX_SHARE, Math.max(SUB_MIN_SHARE, h / total)));
}

/**
 * Balance chart panes using lightweight-charts v5 `setStretchFactor` when supported
 * (falling back to bounded `setHeight` for simple mocks).
 */
export function balanceChartPanes(
  chart: ChartWithPanesLike | null | undefined,
  opts: {
    savedRatios?: readonly (number | undefined)[];
    fallbackHeightsPx?: readonly (number | undefined)[];
    onlyIfViolated?: boolean;
  } = {},
): number[] {
  const panes = chart?.panes?.();
  if (!Array.isArray(panes) || panes.length === 0) return [];

  if (opts.onlyIfViolated) {
    if (panes.length <= 1) return [1];
    const heights = panes.map((p) => p?.getHeight?.());
    if (heights.some((h) => typeof h !== "number" || !Number.isFinite(h) || h < 0)) return [];
    const nums = heights as number[];
    const total = nums.reduce((a, b) => a + b, 0);
    if (!Number.isFinite(total) || total < 120) return [];
    const p0 = nums[0];
    const subs = nums.slice(1);
    const violated = p0 / total < 0.52 || subs.some((h) => h >= p0 || h / total > 0.28);
    if (!violated) return nums.map((h) => h / total);
  }

  const shares = computePaneShares(panes.length - 1, opts.savedRatios);
  if (typeof panes[0]?.setStretchFactor === "function") {
    for (let i = 0; i < panes.length; i++) {
      panes[i]?.setStretchFactor?.(shares[i]);
    }
    return shares;
  }

  for (let i = 1; i < panes.length; i++) {
    const raw = opts.fallbackHeightsPx?.[i - 1] ?? (i === 1 ? 80 : 90);
    const clamped = Math.max(40, Math.min(160, Math.round(raw)));
    panes[i]?.setHeight?.(clamped);
  }
  return shares;
}

/**
 * Remove unused non-primary panes left behind when QT indicators are hidden/removed.
 */
export function pruneEmptyTrailingPanes(
  chart: ChartWithPanesLike | null | undefined,
  opts: { keepPaneIndices?: ReadonlySet<number>; candidateEmptyIndices?: ReadonlySet<number> } = {},
) {
  const panes = chart?.panes?.();
  if (!Array.isArray(panes) || panes.length <= 1 || typeof chart?.removePane !== "function") return;
  for (let i = panes.length - 1; i >= 1; i--) {
    if (opts.keepPaneIndices?.has(i)) continue;
    const p = panes[i];
    if (typeof p?.getSeries === "function") {
      if (p.getSeries().length === 0) chart.removePane(i);
    } else if (opts.candidateEmptyIndices?.has(i)) {
      chart.removePane(i);
    }
  }
}
