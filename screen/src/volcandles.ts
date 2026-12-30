import { customSeriesDefaultOptions, type CustomData, type CustomSeriesPricePlotValues, type ICustomSeriesPaneRenderer, type ICustomSeriesPaneView, type PaneRendererCustomData, type Time } from "lightweight-charts";

// Volume candles: each candle is as wide as its volume, drawn as JZ Charts draws them.

export interface VolumeCandle extends CustomData<Time> {
  open: number;
  high: number;
  low: number;
  close: number;
  volume: number;
}

/** The share of its slot a candle with no volume fills, and one at the start of the busiest tenth. */
const QUIET = 0.68;
const BUSY = 0.84;

/** Each candle's share of its slot, for the volumes in view. Even a quiet one nearly fills it, so the
 * candles stand side by side as plain ones do; the busiest tenth share the rest, so a spike stands
 * out from the merely busy. With no volume at all every candle is equal. */
export function volumeWidths(volumes: number[]): number[] {
  const sorted = volumes.filter((v) => v > 0).sort((a, b) => a - b);
  const most = sorted[sorted.length - 1];
  const busy = sorted[Math.floor((sorted.length - 1) * 0.9)];
  if (!most) return volumes.map(() => 0.8);
  return volumes.map((v) => {
    if (!(v > 0)) return QUIET;
    if (v <= busy) return QUIET + (BUSY - QUIET) * Math.sqrt(v / busy);
    return BUSY + ((1 - BUSY) * Math.log(v / busy)) / Math.log(most / busy);
  });
}

export function volumeCandle(b: { time: unknown; open: number; high: number; low: number; close: number; volume?: number | null }, up: string, down: string): VolumeCandle {
  return { time: b.time as Time, open: b.open, high: b.high, low: b.low, close: b.close, volume: b.volume ?? 0, color: b.close >= b.open ? up : down };
}

export function volumeCandles(): ICustomSeriesPaneView<Time, VolumeCandle> {
  let data: PaneRendererCustomData<Time, VolumeCandle> | null = null;
  const draw: ICustomSeriesPaneRenderer["draw"] = (target, toY) => {
    if (!data?.bars.length || !data.visibleRange) return;
    const bars = data.bars.slice(data.visibleRange.from, data.visibleRange.to);
    const widths = volumeWidths(bars.map((b) => b.originalData.volume));
    const spacing = data.barSpacing;
    target.useBitmapCoordinateSpace(({ context: ctx, horizontalPixelRatio: hr, verticalPixelRatio: vr }) => {
      const slot = spacing * hr;
      const wick = Math.max(1, Math.floor(hr));
      const most = Math.max(wick, Math.floor(slot) - wick);
      bars.forEach((bar, i) => {
        const d = bar.originalData;
        const ys = [d.open, d.high, d.low, d.close].map((p) => toY(p));
        if (ys.some((y) => y === null)) return;
        const [open, high, low, close] = ys.map((y) => Math.round((y as number) * vr));
        const x = Math.round(bar.x * hr);
        const fit = Math.min(most, Math.round(slot * widths[i]));
        // Odd or even as the wick is, so the wick stands in the middle.
        const w = Math.max(Math.min(most, wick + 2), fit - ((fit - wick) % 2));
        const top = Math.min(open, close);
        const tall = Math.max(wick, Math.abs(close - open));
        ctx.fillStyle = bar.barColor;
        ctx.fillRect(x - Math.floor(wick / 2), high, wick, top - high);
        ctx.fillRect(x - Math.floor(wick / 2), top + tall, wick, low - top - tall);
        ctx.fillRect(x - Math.floor(w / 2), top, w, tall);
      });
    });
  };
  return {
    renderer: () => ({ draw }),
    update: (d) => void (data = d),
    priceValueBuilder: (d): CustomSeriesPricePlotValues => [d.high, d.low, d.close],
    isWhitespace: ((d: Partial<VolumeCandle>) => d.close === undefined) as ICustomSeriesPaneView<Time, VolumeCandle>["isWhitespace"],
    defaultOptions: () => customSeriesDefaultOptions,
  };
}
