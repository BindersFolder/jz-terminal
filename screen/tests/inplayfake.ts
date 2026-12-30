/** Made-up answers of the server for AskJ's list, as its contract words them. */
export const NOW = "2026-12-28T15:04:41Z";
export type Sent = { to: string; body: any };

const NAMES: Record<string, string> = { PLMF: "Palmfield Foods", QMVR: "Quimper Marine", GRTW: "Gretna Tools" };
const PRICES: Record<string, [number, number, string]> = { PLMF: [11.24, 62, "You hold 40"], QMVR: [4.86, 53, "Halted 10:14"], GRTW: [2.71, 34, "Nothing yet"], ZLTX: [6.18, 41.2, "Nothing yet"] };

export const listed = (symbol: string) => {
  const [price, change_pct, state] = PRICES[symbol] ?? [null, null, "Nothing yet"];
  return { symbol, name: NAMES[symbol] ?? null, added_at: NOW, price, change_pct, price_at: NOW, state };
};

const ladder = (from: number, step: number, sizes: number[]) => sizes.map((size, i) => ({ price: Math.round((from + step * i) * 100) / 100, size }));

export const stockOf = (symbol: string, on: boolean, over: any = {}) => {
  const x = listed(symbol);
  const p = x.price ?? 5;
  return {
    symbol,
    name: x.name,
    listed: on,
    state: x.state,
    price: x.price,
    change_pct: x.change_pct,
    price_at: NOW,
    book: { at: NOW, age_s: 0.4, bids: ladder(p - 0.01, -0.01, [900, 1400, 2600, 1100, 3200, 800, 4100, 2300, 1700, 5200]), asks: ladder(p + 0.01, 0.01, [700, 1200, 900, 2800, 1500, 1900, 3400, 2100, 1300, 4700]), line: `No sell wall up to $${(p + 0.23).toFixed(2)}` },
    book_why: null,
    tape: {
      at: NOW,
      age_s: 0.2,
      trades: Array.from({ length: 40 }, (_, i) => ({ at: new Date(Date.parse(NOW) - i * 1300).toISOString(), price: Math.round((p + ((i % 3) - 1) / 100) * 100) / 100, size: 100 + ((i * 370) % 900), side: i % 4 === 3 ? null : i % 3 ? "buy" : "sell" })),
      line: "Last minute 18,400, 61% at the ask",
    },
    tape_why: null,
    yours: symbol === "PLMF" ? [{ broker: "Webull", mode: "PAPER", account: "Webull Margin …4021", shares: 40, average: 10.86, read_at: NOW, stop: 10.5, target: 11.9, stop_why: null, orders: [{ side: "buy", shares: 20, kind: "LIMIT", limit: 10.95, stop: null, state: "working" }] }] : [],
    accounts: [{ name: "Schwab LIVE", read_at: null, why: "signed out" }, { name: "Webull Margin …4021 PAPER", read_at: NOW, why: null }],
    yours_why: null,
    news: symbol === "PLMF" ? [{ id: 2, at: "2026-12-28T13:06:00Z", source: "SEC", headline: "Form 8-K: material agreement", screen_only: false, link: "https://www.sec.gov/plmf" }, { id: 1, at: "2026-12-28T13:02:00Z", source: "WireAlpha", headline: "Palmfield Foods to supply a national grocery chain", screen_only: true, link: null }] : [],
    words: symbol === "PLMF" ? [{ at: "2026-12-28T14:36:00Z", text: "A new customer, with first deliveries in spring. No amount is given.", about: "news" }] : [],
    ...over,
  };
};

/** The figures of the book and the tape that the coach goes by. */
export const telemetry = (over: any = {}) => ({
  microstructure: { state: "ABSORPTION", spread_bps: 8.9, micro_price: 11.243, vwap: 10.83, dist_vwap_pct: 3.8, obi_1: 0.42, obi_5: 0.31, obi_10: -0.18, tape: { delta_15s: 6400, cvd_trend: "rising_confirming", prints_per_s_15s: 14.2 }, anomalies: [], schwab_stream_connected: true, ...over },
  hod_alerts: [{ symbol: "ZLTX" }],
  recent_replays: [],
});

export function inplayFake(...symbols: string[]) {
  const f = {
    symbols,
    sent: [] as Sent[],
    cost: { list_usd: 0.004 as number | null, askj_usd: 0.31 as number | null, limit_usd: 1 as number | null, words_off: null as string | null },
    /** What one stock's answer says instead. */
    stock: {} as Record<string, any>,
    /** What the program kept of the readings. */
    words: [] as { symbol: string; at: string; text: string; about: string }[],
    telemetry: telemetry(),
    /** The user's Day and Keep lists. */
    picks: { day: { id: 21, symbols: [] as string[] }, keep: { id: 22, symbols: [] as string[] }, notes: {} as Record<string, string> },
    lists: [] as { id: number; name: string; role: string | null; items: any[] }[],
    instead: undefined as undefined | ((to: string, body: any) => { status: number; data: any } | Promise<{ status: number; data: any }> | undefined),
    list: listed,
    view: () => ({ max: 3, list: f.symbols.map(listed), cost: f.cost }),
    posts: () => f.sent.filter((s) => s.to.startsWith("POST")),
    gets: (part: string) => f.sent.filter((s) => s.to.startsWith(`GET ${part}`)).length,
    fetch: async (path: string, init: RequestInit = {}) => {
      const to = `${init.method ?? "GET"} ${path}`;
      const body = init.body ? JSON.parse(String(init.body)) : undefined;
      f.sent.push({ to, body });
      const r = (await f.instead?.(to, body)) ?? answer(to, body);
      return new Response(JSON.stringify(r.data), { status: r.status });
    },
  };
  const ok = (data: any) => ({ status: 200, data });
  function answer(to: string, body: any) {
    if (to === "GET /api/inplay") return ok(f.view());
    if (to === "POST /api/inplay") {
      const has = f.symbols.includes(body.symbol);
      if (body.do === "remove") f.symbols = f.symbols.filter((s) => s !== body.symbol);
      else if (body.do === "swap") f.symbols = f.symbols.map((s) => (s === body.out ? body.symbol : s));
      else if (!has && f.symbols.length >= 3) return { status: 409, data: { full: true, list: f.symbols } };
      else if (!has) f.symbols = [...f.symbols, body.symbol];
      return ok(f.view());
    }
    if (to.startsWith("GET /api/inplay/stock")) {
      const s = new URL(to.slice(4), "http://x").searchParams.get("symbol")!;
      const v = stockOf(s, f.symbols.includes(s), f.stock[s]);
      return ok({ ...v, words: [...f.words.filter((w) => w.symbol === s), ...v.words] });
    }
    if (to === "POST /api/inplay/read") {
      const word = { at: NOW, text: `${body.symbol} is bought at the ask.`, about: "read" };
      f.words = [{ symbol: body.symbol, ...word }, ...f.words];
      return ok({ word, cost: (f.cost = { ...f.cost, list_usd: 0.012, askj_usd: 0.32 }) });
    }
    if (to === "GET /api/picks") return ok(f.picks);
    if (to === "POST /api/picks") {
      const s = body.symbol as string;
      const off = () => {
        for (const l of [f.picks.day, f.picks.keep]) l.symbols = l.symbols.filter((x) => x !== s);
      };
      if (body.do === "note") f.picks.notes = { ...f.picks.notes, [s]: body.text };
      else off();
      if (body.do === "put" && (body.to === "day" || body.to === "keep")) f.picks[body.to as "day"].symbols.push(s);
      return ok(structuredClone(f.picks));
    }
    if (to === "GET /api/watchlists") return ok({ lists: f.lists });
    if (to === "POST /api/watchlists") return ok({ id: 77, name: body.name, items: [] });
    if (to.startsWith("GET /api/askj/telemetry")) return ok(f.telemetry);
    return ok({});
  }
  return f;
}

export class FakeStream {
  closed = false;
  onerror: ((ev: unknown) => void) | null = null;
  private fns = new Map<string, ((ev: MessageEvent) => void)[]>();
  constructor(readonly url: string) {}
  addEventListener(type: string, fn: (ev: MessageEvent) => void) {
    this.fns.set(type, [...(this.fns.get(type) ?? []), fn]);
  }
  close() {
    this.closed = true;
  }
  emit(type: string, data: unknown) {
    for (const fn of this.fns.get(type) ?? []) fn(new MessageEvent(type, { data: JSON.stringify(data) }));
  }
}
