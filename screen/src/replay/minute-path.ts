// Prices inside a minute that was only recorded whole. The same code as JZ Charts' minute-path.js, so both apps play
// a minute the same way; here the stretch may also have another number of steps.

export interface PathBar {
  time: number;
  open: number;
  high: number;
  low: number;
  close: number;
  volume: number;
}
/** What a price can stand on: the market's name (it picks the path), its price step and decimals. */
export interface Steps {
  id: string;
  tick: number;
  decimals: number;
}

/**
 * A made-up but repeatable way through a candle that has no recorded prices inside. It starts at the open, touches the
 * real high and low, never passes them, and ends at the close. Whether the high or the low comes first is a coin toss,
 * so the order gives nothing away. `time` is in seconds.
 */
export function guessSeconds(m: Steps, bar: PathBar, n = 60): PathBar[] {
  const { open, high, low, close, volume = 0 } = bar;
  if (n < 3) return Array.from({ length: n }, (_, i) => (i === n - 1 ? { ...bar } : { time: bar.time + i, open, high: open, low: open, close: open, volume: 0 }));
  let seed = (bar.time ^ (m.id.charCodeAt(0) * 65537 + m.id.charCodeAt(1) * 257)) >>> 0;
  const rnd = () => {
    seed = (seed + 0x6d2b79f5) >>> 0;
    let x = Math.imul(seed ^ (seed >>> 15), seed | 1);
    x ^= x + Math.imul(x ^ (x >>> 7), x | 61);
    return ((x ^ (x >>> 14)) >>> 0) / 4294967296;
  };
  const inside = (v: number) => Math.min(high, Math.max(low, v));
  const onTick = (v: number) => inside(Number(inside(Math.round(v / m.tick) * m.tick).toFixed(m.decimals)));
  const ends = rnd() < 0.5 ? [high, low] : [low, high];
  const a = 4 + Math.floor(rnd() * 26),
    b = a + 4 + Math.floor(rnd() * (52 - a));
  const first = Math.min(n - 3, Math.floor((a * n) / 60)),
    second = Math.min(n - 2, Math.max(first + 1, Math.floor((b * n) / 60)));
  const stops: [number, number][] = [[-1, open], [first, ends[0]], [second, ends[1]], [n - 1, close]];
  const at: number[] = [];
  for (let k = 1; k < stops.length; k++) {
    const [s0, p0] = stops[k - 1],
      [s1, p1] = stops[k],
      len = s1 - s0;
    const walk = [0];
    for (let i = 1; i <= len; i++) walk.push(walk[i - 1] + rnd() + rnd() - 1);
    // A longer stretch strays as far as a minute does, not further with every step.
    const stray = (high - low) * 0.12 * Math.min(1, Math.sqrt(60 / n));
    for (let i = 1; i < len; i++) at.push(onTick(p0 + ((p1 - p0) * i) / len + stray * (walk[i] - (walk[len] * i) / len)));
    at.push(p1);
  }
  const share = at.map(() => 0.3 + rnd()),
    sum = share.reduce((x, y) => x + y, 0);
  let was = open,
    dealt = 0,
    part = 0;
  return at.map((p, i) => {
    part += share[i];
    const upTo = i === n - 1 ? volume : Math.floor((volume * part) / sum);
    const s = { time: bar.time + i, open: was, high: Math.max(was, p), low: Math.min(was, p), close: p, volume: upTo - dealt };
    dealt = upTo;
    was = p;
    return s;
  });
}

const gcd = (a: number, b: number): number => (b ? gcd(b, a % b) : a);

/** The price step and decimals some candles were traded in, read from their own prices. */
export function stepsOf(id: string, bars: { open: number; high: number; low: number; close: number }[]): Steps {
  const prices = bars.flatMap((b) => [b.open, b.high, b.low, b.close]);
  const decimals = Math.min(6, prices.reduce((n, p) => Math.max(n, String(p).split(".")[1]?.length ?? 0), 2));
  const scale = 10 ** decimals;
  const tick = prices.reduce((g, p) => gcd(g, Math.round(Math.abs(p) * scale)), 0) / scale;
  return { id, tick: tick > 0 && tick <= 0.25 ? tick : 10 ** -decimals, decimals };
}
