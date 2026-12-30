import { customSeriesDefaultOptions, type CustomSeriesPricePlotValues, type ICustomSeriesPaneView, type Time } from "lightweight-charts";

/** Session shading as one even ground: a histogram leaves a line between its columns, which wide candles turn into stripes.
 *  With `line`, only a thin line where the candle's room starts, as between two days. */
export function sessionBands(line = false): ICustomSeriesPaneView<Time, any, any> {
  let data: any = null;
  const draw = (target: any) =>
    target.useBitmapCoordinateSpace(({ context, bitmapSize, horizontalPixelRatio: k }: any) => {
      if (!data?.visibleRange) return;
      const half = data.barSpacing / 2;
      for (let i = data.visibleRange.from; i < data.visibleRange.to; i++) {
        const b = data.bars[i];
        const [from, to] = [Math.round((b.x - half) * k), Math.round((b.x + half) * k)];
        context.fillStyle = b.barColor;
        context.fillRect(from, 0, line ? Math.max(1, Math.floor(k)) : to - from, bitmapSize.height);
      }
    });
  return {
    renderer: () => ({ draw }),
    update: (d) => (data = d),
    priceValueBuilder: (): CustomSeriesPricePlotValues => [1],
    // The library asks again under the mouse, without the color: that threw "Assertion failed" there.
    isWhitespace: ((d: any) => d.value === undefined) as any,
    defaultOptions: () => customSeriesDefaultOptions,
  };
}
