export const st = { charts: [] as any[] };
/** Where the candles are: a test may make it short. */
export const mainPane = { height: 300 };

function make() {
  const pane = () => ({ setHeight() {}, getHeight: () => 200 });
  const panes: any[] = [pane()];
  const ts: any = {
    range: null as any,
    /** The newest candle's place. As in the library, a view that holds it moves along when candles are added, unless told not to. */
    base: -1,
    goesAlong: true,
    least: 0.5,
    logicalToCoordinate: (l: number) => l * 50,
    coordinateToLogical: (x: number) => x / 50,
    width: () => 500,
    moved: new Set<(r: any) => void>(),
    subscribeVisibleLogicalRangeChange: (f: any) => ts.moved.add(f),
    unsubscribeVisibleLogicalRangeChange: (f: any) => ts.moved.delete(f),
    setVisibleLogicalRange(r: any) {
      ts.range = r;
      ts.moved.forEach((f: any) => f(r));
    },
    getVisibleLogicalRange: () => ts.range,
    fitContent() {},
    applyOptions(o: any) {
      ts.goesAlong = o?.shiftVisibleRangeOnNewBar ?? ts.goesAlong;
      ts.least = o?.minBarSpacing ?? ts.least;
    },
  };
  const c: any = {
    series: [] as any[],
    panes: () => panes,
    removePane: (i: number) => panes.splice(i, 1),
    addCustomSeries(_view: unknown, opts: any, paneIndex = 0) {
      return this.addSeries("custom", opts, paneIndex);
    },
    addSeries(kind: string, opts: any, paneIndex = 0) {
      while (panes.length <= paneIndex) panes.push(pane());
      const s: any = {
        kind,
        opts,
        data: [] as any[],
        updates: [] as any[],
        setData: (d: any[]) => {
          s.data = d;
          const was = ts.base;
          ts.base = Math.max(...c.series.map((x: any) => x.data.length)) - 1;
          const by = ts.base - was;
          if (ts.goesAlong && ts.range && was >= 0 && by > 0 && ts.range.from <= was && ts.range.to >= was)
            ts.range = { from: ts.range.from + by, to: ts.range.to + by };
        },
        update: (d: any) => s.updates.push(d),
        applyOptions: (o: any) => Object.assign(s.opts, o),
        priceScale: () => ({ applyOptions() {} }),
        createPriceLine() {},
        priceToCoordinate: (p: number) => (40 - p) * 30,
        coordinateToPrice: (y: number) => 40 - y / 30,
      };
      c.series.push(s);
      return s;
    },
    removeSeries(s: any) {
      c.series = c.series.filter((x: any) => x !== s);
    },
    subscribeCrosshairMove() {},
    unsubscribeCrosshairMove() {},
    click: null as any,
    subscribeClick: (f: any) => (c.click = f),
    unsubscribeClick: (f: any) => c.click === f && (c.click = null),
    paneSize: () => ({ width: 440, height: mainPane.height }),
    priceScale: () => ({ width: () => 60 }),
    timeScale: () => ts,
    remove() {},
  };
  st.charts.push(c);
  return c;
}

export const chartLib = {
  ColorType: { Solid: "solid" },
  LineStyle: { Solid: 0, Dotted: 1, Dashed: 2 },
  CandlestickSeries: "candles",
  BarSeries: "bars",
  LineSeries: "line",
  AreaSeries: "area",
  BaselineSeries: "baseline",
  HistogramSeries: "histogram",
  createChart: () => make(),
};

/** Half-hour bars of one morning, for a made-up server asked for bars inside the day. */
export function halfHours(close = 31) {
  const from = Date.UTC(2026, 11, 1, 9, 30) / 1000;
  return Array.from({ length: 4 }, (_, i) => ({ time: from + i * 1800, utc: from + i * 1800 + 5 * 3600, open: 30, high: 33, low: 29, close, volume: 1000 + i }));
}
