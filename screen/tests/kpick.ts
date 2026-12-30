export type Handler = unknown | ((path: string) => unknown);

// The server's /api/kalshi/pick, built from a test's own market, event, history and book answers.
export async function pickOf(by: Record<string, Handler>, path: string): Promise<any> {
  const t = new URL(path, "http://x").searchParams.get("ticker") ?? "";
  const call = async (_: string, p: string): Promise<any> => {
    const key = Object.keys(by).find((k) => p.startsWith(k));
    const v = key ? by[key] : undefined;
    if (v === undefined) return { error: "no such endpoint" };
    return await (typeof v === "function" ? (v as (p: string) => unknown)(p) : v);
  };
  const market = await call("/api/kalshi/market", `/api/kalshi/market?ticker=${t}`);
  if (!market || typeof market !== "object" || "error" in market) return market ?? { error: "no market" };
  const ev = market.event_ticker ? await call("/api/kalshi/event", `/api/kalshi/event?ticker=${market.event_ticker}`) : null;
  const history = await call("/api/kalshi/history", `/api/kalshi/history?ticker=${t}&range=1d`);
  const book = await call("/api/kalshi/book", `/api/kalshi/book?ticker=${t}`);
  const day = by["/api/kalshi/pick-day"];
  return {
    ...(day === undefined ? {} : { day }),
    site: market.site,
    ticker: market.ticker,
    market,
    event: ev ? { event_ticker: market.event_ticker, ...ev } : null,
    history,
    book: { ...book, read_at: book?.read_at ?? market.read_at },
    read_at: market.read_at,
  };
}

export const isPick = (path: string) => path.startsWith("/api/kalshi/pick");
