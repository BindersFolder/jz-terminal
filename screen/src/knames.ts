import { h, num } from "./ui";
import { clock } from "./fmt";
import { nyClose } from "./kview";

export const NOT_READ = "not read";

const text = (x: unknown) => (typeof x === "string" ? x.trim() : "");

/// When a market closes: a countdown under an hour, else the day and time in New York.
export function closesWords(iso: unknown, nowMs: number): string {
  const s = text(iso);
  const at = Date.parse(s);
  if (!s || !Number.isFinite(at)) return "";
  const left = at - nowMs;
  if (left > 0 && left < 3600_000) {
    const m = Math.floor(left / 60_000);
    return m >= 1 ? `closes in ${m} min` : `closes in ${Math.max(1, Math.ceil(left / 1000))} s`;
  }
  const when = nyClose(s, nowMs);
  return when ? `${left <= 0 ? "closed" : "closes"} ${when} NY` : "";
}

/// A row's market: its name with the ticker grey beside it, or the ticker grey and "not read".
export function nameCell(ticker: string, name: unknown, src?: string | null): HTMLElement {
  const n = text(name);
  if (n && n !== ticker) return h("span", { class: "k-named" }, num(n, src), " ", h("span", { class: "dim small k-tk" }, ticker));
  return h("span", { class: "k-named" }, h("span", { class: "dim k-tk" }, ticker), h("span", { class: "dim small" }, ` · name ${NOT_READ}`));
}

/// A change in cents with its arrow: "▲ 3¢", "▼ 1.5¢", "= 0¢".
export function moveWords(d: number): string {
  const r = Math.round(d * 100) / 100;
  return `${r > 0 ? "▲" : r < 0 ? "▼" : "="} ${Math.abs(r).toLocaleString("en-US", { maximumFractionDigits: 2 })}¢`;
}

/// The YES price a row shows: the last trade, else the mid.
export function yesPrice(q: { last?: unknown; yes_bid?: unknown; yes_ask?: unknown }): number | null {
  if (typeof q.last === "number") return q.last;
  if (typeof q.yes_bid === "number" && typeof q.yes_ask === "number") return (q.yes_bid + q.yes_ask) / 2;
  return null;
}

/// A list row's day change: its YES price less Kalshi's price a day ago.
export function dayOf(q: { last?: unknown; yes_bid?: unknown; yes_ask?: unknown }, prev: unknown): number | null {
  const now = yesPrice(q);
  return now === null || typeof prev !== "number" ? null : now - prev;
}

const INDEX_NAMES: Record<string, string> = {
  BRTI: "Bitcoin index",
  ETHUSD_RTI: "Ether index",
  SOLUSD_RTI: "Solana index",
  XRPUSD_RTI: "XRP index",
};

/// A CF Benchmarks real-time index by its plain name, its code in brackets.
export function indexName(id: string): string {
  return INDEX_NAMES[id] ? `${INDEX_NAMES[id]} (${id})` : `${id} (name ${NOT_READ})`;
}

/// A link to a page of Kalshi's or a settlement source: http or https only, opened apart.
export function safeLink(url: unknown, words: string): HTMLElement | null {
  const u = text(url);
  if (!/^https?:\/\//i.test(u)) return null;
  return h("a", { href: u, target: "_blank", rel: "noopener noreferrer" }, words);
}

export type Level = { price: number; size: number };
export type Trade = { id: string; price: number; size: number; taker?: string; at_ms: number };

const levels = (x: unknown): Level[] =>
  (Array.isArray(x) ? x : []).filter((l) => l && typeof l.price === "number" && typeof l.size === "number");

export type PerpCategory = "Crypto" | "Stocks" | "Metals" | "Macro" | "Other";

export interface NewsQuery {
  symbol?: string;
  filter?: "markets" | "fed" | "oil" | "all";
  match?: string[];
  label: string;
}

export interface PerpDisplay {
  name: string;
  asset: string;
  unitLabel: string;
  unitQty: number | null;
  contractSize: number | null;
  spotPrice: number | null;
  impliedSpot: number | null;
  description: string;
  searchText: string;
  news: NewsQuery | null;
}

/** Format contract quantities without scientific notation or trailing zeroes (e.g. 0.0001 -> "0.0001"). */
export function fmtUnitQty(n: number): string {
  return n.toFixed(8).replace(/\.?0+$/, "");
}

/** Format spot equivalent price cleanly ($46,859.00 for >= $1, $0.7824 for < $1). */
export function fmtSpotPrice(v: number): string {
  if (Math.abs(v) >= 1) return "$" + v.toLocaleString("en-US", { minimumFractionDigits: 2, maximumFractionDigits: 2 });
  return "$" + v.toLocaleString("en-US", { minimumFractionDigits: 4, maximumFractionDigits: 4 });
}

export interface PredDisplay {
  badge: string;
  plainTitle: string;
  summary: string;
  news: NewsQuery | null;
}

type AssetMeta = { name: string; desc: string; news: NewsQuery | null; keywords?: string };

const PERP_ASSETS: Record<string, AssetMeta> = {
  BTC: {
    name: "Bitcoin",
    desc: "Tracks Bitcoin spot price via CF Benchmarks BRTI with no expiration date.",
    news: { filter: "markets", match: ["bitcoin", "btc", "crypto"], label: "Bitcoin headlines" },
    keywords: "btc bitcoin brti crypto",
  },
  ETH: {
    name: "Ethereum",
    desc: "Tracks Ethereum (Ether) spot price via CF Benchmarks with no expiration date.",
    news: { filter: "markets", match: ["ethereum", "ether", "eth", "crypto"], label: "Ethereum headlines" },
    keywords: "eth ether ethereum crypto",
  },
  SOL: {
    name: "Solana",
    desc: "Tracks Solana spot price via CF Benchmarks with no expiration date.",
    news: { filter: "markets", match: ["solana", "sol", "crypto"], label: "Solana headlines" },
    keywords: "sol solana crypto",
  },
  XRP: {
    name: "XRP",
    desc: "Tracks XRP spot price via CF Benchmarks with no expiration date.",
    news: { filter: "markets", match: ["xrp", "ripple", "crypto"], label: "XRP headlines" },
    keywords: "xrp ripple crypto",
  },
  HYPE: {
    name: "Hyperliquid",
    desc: "Tracks Hyperliquid (HYPE) token price with no expiration date.",
    news: { filter: "markets", match: ["hyperliquid", "hype", "crypto"], label: "HYPE headlines" },
    keywords: "hype hyperliquid crypto",
  },
  LINK: {
    name: "Chainlink",
    desc: "Tracks Chainlink (LINK) token price with no expiration date.",
    news: { filter: "markets", match: ["chainlink", "link", "crypto"], label: "Chainlink headlines" },
    keywords: "link chainlink crypto",
  },
  ZEC: {
    name: "Zcash",
    desc: "Tracks Zcash (ZEC) price with no expiration date.",
    news: { filter: "markets", match: ["zcash", "zec", "crypto"], label: "Zcash headlines" },
    keywords: "zec zcash crypto",
  },
  DOGE: {
    name: "Dogecoin",
    desc: "Tracks Dogecoin (DOGE) price with no expiration date.",
    news: { filter: "markets", match: ["dogecoin", "doge", "crypto"], label: "Dogecoin headlines" },
    keywords: "doge dogecoin crypto",
  },
  SUI: {
    name: "Sui",
    desc: "Tracks Sui (SUI) token price with no expiration date.",
    news: { filter: "markets", match: ["sui", "crypto"], label: "Sui headlines" },
    keywords: "sui crypto",
  },
  DOT: {
    name: "Polkadot",
    desc: "Tracks Polkadot (DOT) token price with no expiration date.",
    news: { filter: "markets", match: ["polkadot", "dot", "crypto"], label: "Polkadot headlines" },
    keywords: "dot polkadot crypto",
  },
  UNI: {
    name: "Uniswap",
    desc: "Tracks Uniswap (UNI) token price with no expiration date.",
    news: { filter: "markets", match: ["uniswap", "uni", "crypto"], label: "Uniswap headlines" },
    keywords: "uni uniswap crypto",
  },
  LTC: {
    name: "Litecoin",
    desc: "Tracks Litecoin (LTC) price with no expiration date.",
    news: { filter: "markets", match: ["litecoin", "ltc", "crypto"], label: "Litecoin headlines" },
    keywords: "ltc litecoin crypto",
  },
  KPEPE: {
    name: "Pepe (1,000x)",
    desc: "Tracks 1,000 Pepe (kPEPE) tokens per unit with no expiration date.",
    news: { filter: "markets", match: ["pepe", "crypto", "memecoin"], label: "Crypto headlines" },
    keywords: "kpepe pepe meme crypto",
  },
  PEPE: {
    name: "Pepe",
    desc: "Tracks Pepe (PEPE) token price with no expiration date.",
    news: { filter: "markets", match: ["pepe", "crypto"], label: "Crypto headlines" },
    keywords: "pepe meme crypto",
  },
  HBAR: {
    name: "Hedera",
    desc: "Tracks Hedera (HBAR) token price with no expiration date.",
    news: { filter: "markets", match: ["hedera", "hbar", "crypto"], label: "Hedera headlines" },
    keywords: "hbar hedera crypto",
  },
  ADA: {
    name: "Cardano",
    desc: "Tracks Cardano (ADA) price with no expiration date.",
    news: { filter: "markets", match: ["cardano", "ada", "crypto"], label: "Cardano headlines" },
    keywords: "ada cardano crypto",
  },
  AVAX: {
    name: "Avalanche",
    desc: "Tracks Avalanche (AVAX) price with no expiration date.",
    news: { filter: "markets", match: ["avalanche", "avax", "crypto"], label: "Avalanche headlines" },
    keywords: "avax avalanche crypto",
  },
  BCH: {
    name: "Bitcoin Cash",
    desc: "Tracks Bitcoin Cash (BCH) price with no expiration date.",
    news: { filter: "markets", match: ["bitcoin cash", "bch", "crypto"], label: "BCH headlines" },
    keywords: "bch bitcoin cash crypto",
  },
  AAVE: {
    name: "Aave",
    desc: "Tracks Aave (AAVE) token price with no expiration date.",
    news: { filter: "markets", match: ["aave", "crypto"], label: "Aave headlines" },
    keywords: "aave crypto",
  },
  GOLD: {
    name: "Gold",
    desc: "Tracks Gold spot price with no expiration date.",
    news: { filter: "markets", match: ["gold", "xau", "bullion", "metals"], label: "Gold headlines" },
    keywords: "gold xau metal metals",
  },
  XAU: {
    name: "Gold",
    desc: "Tracks Gold spot price with no expiration date.",
    news: { filter: "markets", match: ["gold", "xau", "bullion", "metals"], label: "Gold headlines" },
    keywords: "gold xau metal metals",
  },
  SILVER: {
    name: "Silver",
    desc: "Tracks Silver spot price with no expiration date.",
    news: { filter: "markets", match: ["silver", "xag", "metals"], label: "Silver headlines" },
    keywords: "silver xag metal metals",
  },
  XAG: {
    name: "Silver",
    desc: "Tracks Silver spot price with no expiration date.",
    news: { filter: "markets", match: ["silver", "xag", "metals"], label: "Silver headlines" },
    keywords: "silver xag metal metals",
  },
  COPPER: {
    name: "Copper",
    desc: "Tracks Copper price with no expiration date.",
    news: { filter: "markets", match: ["copper", "metals"], label: "Copper headlines" },
    keywords: "copper metal metals",
  },
  PLATINUM: {
    name: "Platinum",
    desc: "Tracks Platinum price with no expiration date.",
    news: { filter: "markets", match: ["platinum", "metals"], label: "Platinum headlines" },
    keywords: "platinum metal metals",
  },
  OIL: {
    name: "Crude Oil",
    desc: "Tracks crude oil benchmark price with no expiration date.",
    news: { filter: "oil", label: "Oil headlines" },
    keywords: "oil wti crude energy",
  },
  WTI: {
    name: "Crude Oil (WTI)",
    desc: "Tracks West Texas Intermediate crude oil price with no expiration date.",
    news: { filter: "oil", label: "Oil headlines" },
    keywords: "oil wti crude energy",
  },
  BRENT: {
    name: "Brent Crude Oil",
    desc: "Tracks Brent crude oil price with no expiration date.",
    news: { filter: "oil", label: "Oil headlines" },
    keywords: "oil brent crude energy",
  },
  NATGAS: {
    name: "Natural Gas",
    desc: "Tracks natural gas price with no expiration date.",
    news: { filter: "oil", match: ["natural gas", "natgas", "gas", "energy"], label: "Energy headlines" },
    keywords: "natgas natural gas energy",
  },
  US500: {
    name: "S&P 500",
    desc: "Perpetual contract tracking the S&P 500 index of 500 large US stocks.",
    news: { filter: "markets", label: "Market headlines" },
    keywords: "s&p sp500 spx us500 mq5ct index macro",
  },
  US2000: {
    name: "Russell 2000",
    desc: "Perpetual contract tracking the Russell 2000 US small-cap stock index.",
    news: { filter: "markets", label: "Market headlines" },
    keywords: "russell us2000 rty iwm mq2mt small cap index macro",
  },
  USTECH100: {
    name: "Nasdaq 100",
    desc: "Perpetual contract tracking the Nasdaq 100 index of large US tech and growth stocks.",
    news: { filter: "markets", label: "Market headlines" },
    keywords: "nasdaq ustech100 ndx qqq mqbustqt tech index macro",
  },
  SPY: { name: "S&P 500 ETF (SPY)", desc: "Tracks SPDR S&P 500 ETF Trust (SPY) with no expiration date.", news: { symbol: "SPY", label: "SPY headlines" }, keywords: "spy s&p etf" },
  QQQ: { name: "Nasdaq 100 ETF (QQQ)", desc: "Tracks Invesco QQQ Trust (Nasdaq 100 ETF) with no expiration date.", news: { symbol: "QQQ", label: "QQQ headlines" }, keywords: "qqq nasdaq etf" },
  IWM: { name: "Russell 2000 ETF (IWM)", desc: "Tracks iShares Russell 2000 ETF (IWM) with no expiration date.", news: { symbol: "IWM", label: "IWM headlines" }, keywords: "iwm russell etf" },
  ASML: { name: "ASML", desc: "Tracks ASML Holding N.V. (ASML) share price with no expiration date.", news: { symbol: "ASML", label: "ASML headlines" } },
  LLY: { name: "Eli Lilly", desc: "Tracks Eli Lilly and Company (LLY) share price with no expiration date.", news: { symbol: "LLY", label: "LLY headlines" } },
  BLK: { name: "BlackRock", desc: "Tracks BlackRock, Inc. (BLK) share price with no expiration date.", news: { symbol: "BLK", label: "BLK headlines" } },
  MU: { name: "Micron", desc: "Tracks Micron Technology (MU) share price with no expiration date.", news: { symbol: "MU", label: "MU headlines" } },
  COST: { name: "Costco", desc: "Tracks Costco Wholesale (COST) share price with no expiration date.", news: { symbol: "COST", label: "COST headlines" } },
  GS: { name: "Goldman Sachs", desc: "Tracks Goldman Sachs Group (GS) share price with no expiration date.", news: { symbol: "GS", label: "GS headlines" } },
  GEV: { name: "GE Vernova", desc: "Tracks GE Vernova (GEV) share price with no expiration date.", news: { symbol: "GEV", label: "GEV headlines" } },
  META: { name: "Meta", desc: "Tracks Meta Platforms (META) share price with no expiration date.", news: { symbol: "META", label: "META headlines" } },
  STX: { name: "Seagate", desc: "Tracks Seagate Technology (STX) share price with no expiration date.", news: { symbol: "STX", label: "STX headlines" } },
  AMD: { name: "AMD", desc: "Tracks Advanced Micro Devices (AMD) share price with no expiration date.", news: { symbol: "AMD", label: "AMD headlines" } },
  TMO: { name: "Thermo Fisher", desc: "Tracks Thermo Fisher Scientific (TMO) share price with no expiration date.", news: { symbol: "TMO", label: "TMO headlines" } },
  SPOT: { name: "Spotify", desc: "Tracks Spotify Technology (SPOT) share price with no expiration date.", news: { symbol: "SPOT", label: "SPOT headlines" } },
  CAT: { name: "Caterpillar", desc: "Tracks Caterpillar Inc. (CAT) share price with no expiration date.", news: { symbol: "CAT", label: "CAT headlines" } },
  DE: { name: "Deere & Co.", desc: "Tracks Deere & Company (DE) share price with no expiration date.", news: { symbol: "DE", label: "DE headlines" } },
  BRKB: { name: "Berkshire Hathaway B", desc: "Tracks Berkshire Hathaway Class B (BRK.B) share price with no expiration date.", news: { symbol: "BRK.B", label: "BRK.B headlines" }, keywords: "brk.b brkb berkshire buffett" },
  PANW: { name: "Palo Alto Networks", desc: "Tracks Palo Alto Networks (PANW) share price with no expiration date.", news: { symbol: "PANW", label: "PANW headlines" } },
  MA: { name: "Mastercard", desc: "Tracks Mastercard Incorporated (MA) share price with no expiration date.", news: { symbol: "MA", label: "MA headlines" } },
  LMT: { name: "Lockheed Martin", desc: "Tracks Lockheed Martin (LMT) share price with no expiration date.", news: { symbol: "LMT", label: "LMT headlines" } },
  APP: { name: "AppLovin", desc: "Tracks AppLovin Corporation (APP) share price with no expiration date.", news: { symbol: "APP", label: "APP headlines" } },
  NVDA: { name: "Nvidia", desc: "Tracks NVIDIA Corporation (NVDA) share price with no expiration date.", news: { symbol: "NVDA", label: "NVDA headlines" } },
  AAPL: { name: "Apple", desc: "Tracks Apple Inc. (AAPL) share price with no expiration date.", news: { symbol: "AAPL", label: "AAPL headlines" } },
  MSFT: { name: "Microsoft", desc: "Tracks Microsoft Corporation (MSFT) share price with no expiration date.", news: { symbol: "MSFT", label: "MSFT headlines" } },
  TSLA: { name: "Tesla", desc: "Tracks Tesla, Inc. (TSLA) share price with no expiration date.", news: { symbol: "TSLA", label: "TSLA headlines" } },
  AMZN: { name: "Amazon", desc: "Tracks Amazon.com, Inc. (AMZN) share price with no expiration date.", news: { symbol: "AMZN", label: "AMZN headlines" } },
  GOOGL: { name: "Alphabet", desc: "Tracks Alphabet Inc. (GOOGL) share price with no expiration date.", news: { symbol: "GOOGL", label: "GOOGL headlines" } },
  GOOG: { name: "Alphabet", desc: "Tracks Alphabet Inc. (GOOG) share price with no expiration date.", news: { symbol: "GOOG", label: "GOOG headlines" } },
  NFLX: { name: "Netflix", desc: "Tracks Netflix, Inc. (NFLX) share price with no expiration date.", news: { symbol: "NFLX", label: "NFLX headlines" } },
  PLTR: { name: "Palantir", desc: "Tracks Palantir Technologies (PLTR) share price with no expiration date.", news: { symbol: "PLTR", label: "PLTR headlines" } },
  COIN: { name: "Coinbase", desc: "Tracks Coinbase Global (COIN) share price with no expiration date.", news: { symbol: "COIN", label: "COIN headlines" } },
  MSTR: { name: "Strategy (MSTR)", desc: "Tracks Strategy Inc. (MSTR) share price with no expiration date.", news: { symbol: "MSTR", label: "MSTR headlines" } },
};

const UNDER_TO_ASSET: Record<string, string> = {
  BRTI: "BTC",
  ETHUSD_RTI: "ETH",
  SOLUSD_RTI: "SOL",
  XRPUSD_RTI: "XRP",
  HYPEUSD_RTI: "HYPE",
  MQ5CT: "US500",
  MQ2MT: "US2000",
  MQBUSTQT: "USTECH100",
  "BRK.B": "BRKB",
  SPX: "US500",
  NDX: "USTECH100",
};

const SPORTS_PREFIX_RE = /^(?:KX)?(?:NBA|NFL|NCAA|NHL|MLB|SOCCER|MLS|EPL|UFC|PGA|ATP|WTA|F1|NASCAR|BOX|WNBA|SPORTS|GOLF|TENNIS|MMA|ESPORTS|CRICKET|RUGBY|CHESS|DARTS)/i;

type PredMeta = { badge: string; summary: string; news: NewsQuery | null };

const PRED_SERIES: [RegExp, PredMeta][] = [
  [/^KXBTC15M/i, { badge: "Bitcoin 15-Min Up/Down", summary: "Resolves YES if Bitcoin (CF Benchmarks BRTI) finishes at or above the target price at the end of this 15-minute window.", news: { filter: "markets", match: ["bitcoin", "btc", "crypto"], label: "Bitcoin headlines" } }],
  [/^KXETH15M/i, { badge: "Ethereum 15-Min Up/Down", summary: "Resolves YES if Ethereum (CF Benchmarks ETHUSD_RTI) finishes at or above the target price at the end of this 15-minute window.", news: { filter: "markets", match: ["ethereum", "ether", "eth", "crypto"], label: "Ethereum headlines" } }],
  [/^KXSOL15M/i, { badge: "Solana 15-Min Up/Down", summary: "Resolves YES if Solana (CF Benchmarks SOLUSD_RTI) finishes at or above the target price at the end of this 15-minute window.", news: { filter: "markets", match: ["solana", "sol", "crypto"], label: "Solana headlines" } }],
  [/^KXXRP15M/i, { badge: "XRP 15-Min Up/Down", summary: "Resolves YES if XRP (CF Benchmarks XRPUSD_RTI) finishes at or above the target price at the end of this 15-minute window.", news: { filter: "markets", match: ["xrp", "ripple", "crypto"], label: "XRP headlines" } }],
  [/^KXGOLD15M/i, { badge: "Gold 15-Min Up/Down", summary: "Resolves YES if Gold finishes at or above the target price at the end of this 15-minute window.", news: { filter: "markets", match: ["gold", "xau", "bullion", "metals"], label: "Gold headlines" } }],
  [/^KX(?:BTCD|BTCMINH)/i, { badge: "Bitcoin Price Target", summary: "Binary event contract on where Bitcoin (CF Benchmarks BRTI) trades at expiration. Pays $1.00 if YES, $0.00 if NO.", news: { filter: "markets", match: ["bitcoin", "btc", "crypto"], label: "Bitcoin headlines" } }],
  [/^KXETHD/i, { badge: "Ethereum Price Target", summary: "Binary event contract on where Ethereum trades at expiration. Pays $1.00 if YES, $0.00 if NO.", news: { filter: "markets", match: ["ethereum", "ether", "eth", "crypto"], label: "Ethereum headlines" } }],
  [/^KX(?:SOLD|SOLMINH)/i, { badge: "Solana Price Target", summary: "Binary event contract on where Solana trades at expiration. Pays $1.00 if YES, $0.00 if NO.", news: { filter: "markets", match: ["solana", "sol", "crypto"], label: "Solana headlines" } }],
  [/^KXDEMOFUTHOURLY/i, { badge: "Hourly Futures Demo", summary: "Demo hourly futures contract used for testing. Pays $1.00 if YES, $0.00 if NO.", news: null }],
  [/^KX(?:FED|FOMC)/i, { badge: "Federal Reserve Rate", summary: "Binary contract on the Federal Reserve policy rate decision. Pays $1.00 if YES, $0.00 if NO.", news: { filter: "fed", label: "Fed headlines" } }],
  [/^KX(?:CPI|INFL)/i, { badge: "CPI Inflation", summary: "Binary contract on the US Consumer Price Index inflation release. Pays $1.00 if YES, $0.00 if NO.", news: { filter: "fed", label: "Fed & CPI headlines" } }],
  [/^KXGDP/i, { badge: "US GDP Growth", summary: "Binary contract on US GDP growth reporting. Pays $1.00 if YES, $0.00 if NO.", news: { filter: "markets", label: "Market headlines" } }],
  [/^KX(?:SPX|INX)/i, { badge: "S&P 500", summary: "Binary contract on the S&P 500 index level. Pays $1.00 if YES, $0.00 if NO.", news: { filter: "markets", label: "Market headlines" } }],
  [/^KXNDX/i, { badge: "Nasdaq 100", summary: "Binary contract on the Nasdaq 100 index level. Pays $1.00 if YES, $0.00 if NO.", news: { filter: "markets", label: "Market headlines" } }],
  [/^KXGOLD/i, { badge: "Gold", summary: "Binary contract on Gold price level. Pays $1.00 if YES, $0.00 if NO.", news: { filter: "markets", match: ["gold", "xau", "bullion", "metals"], label: "Gold headlines" } }],
  [/^KX(?:OIL|WTI)/i, { badge: "Crude Oil", summary: "Binary contract on crude oil price level. Pays $1.00 if YES, $0.00 if NO.", news: { filter: "oil", label: "Oil headlines" } }],
];

function normAssetKey(raw: string): string {
  const clean = raw.trim().toUpperCase().replace(/-USD$/, "").replace(/PERP\d*$/, "");
  if (clean === "BRK.B") return "BRKB";
  return UNDER_TO_ASSET[clean] ?? clean;
}

/** Translate raw Kalshi perp titles (e.g. ".0001 BTC", "ASMLPERP", "US500") into plain English. */
export function perpDisplay(m: any): PerpDisplay {
  const tk = text(m?.ticker);
  const title = text(m?.title);
  const under = text(m?.underlying);
  const mock = isMockPerp(m);

  let titleQty: number | null = null;
  let titleUnitLabel = "";
  let symRaw = "";

  const fracMatch = title.match(/^(\d*\.?\d+)\s+([A-Za-z0-9._-]+)$/);
  if (fracMatch) {
    const qty = Number(fracMatch[1]);
    if (Number.isFinite(qty) && qty > 0) {
      titleQty = qty;
      const qtyNice = fracMatch[1].startsWith(".") ? `0${fracMatch[1]}` : fracMatch[1];
      titleUnitLabel = `${qtyNice} ${fracMatch[2]}`;
      symRaw = fracMatch[2];
    }
  } else if (title && !mock) {
    const perpMatch = title.match(/^([A-Za-z0-9.]+)PERP\d*$/i);
    symRaw = perpMatch ? perpMatch[1] : title;
  }

  const tkBaseMatch = tk.match(/^KX([A-Za-z0-9.]+?)PERP\d*(?:-|$)/i);
  const keyCandidates = [symRaw, tkBaseMatch?.[1] ?? "", under].map(normAssetKey).filter(Boolean);
  const hitKey = keyCandidates.find((k) => PERP_ASSETS[k]);
  const meta = hitKey ? PERP_ASSETS[hitKey] : undefined;

  const fallbackAsset = (() => {
    if (title && !fracMatch && !/PERP\d*$/i.test(title)) return title;
    if (symRaw) return symRaw.replace(/-USD$/i, "").replace(/PERP\d*$/i, "");
    if (tkBaseMatch?.[1]) return tkBaseMatch[1];
    return tk || "Perpetual";
  })();

  const asset = meta?.name ?? fallbackAsset;
  const name = mock ? title || tk : /perpetual$/i.test(asset) ? asset : `${asset} Perpetual`;

  const rawContractSize = typeof m?.contract_size === "number" && Number.isFinite(m.contract_size) && m.contract_size > 0 ? m.contract_size : null;
  const mult = typeof m?.underlying_multiplier === "number" && Number.isFinite(m.underlying_multiplier) && m.underlying_multiplier > 0 ? m.underlying_multiplier : 1;
  const apiSize = rawContractSize !== null ? rawContractSize * mult : null;
  const contractSize = apiSize ?? titleQty;

  let unitLabel = titleUnitLabel;
  if (apiSize !== null && !mock) {
    if (hitKey === "KPEPE" || /kpepe/i.test(titleUnitLabel)) {
      unitLabel = "1000 kPEPE";
    } else if (hitKey && ["GOLD", "XAU", "SILVER", "XAG", "PLATINUM"].includes(hitKey)) {
      unitLabel = `${fmtUnitQty(apiSize)} oz`;
    } else if (hitKey && ["US500", "US2000", "USTECH100"].includes(hitKey)) {
      unitLabel = `${fmtUnitQty(apiSize)} index`;
    } else if (perpCategory(m) === "Stocks" || (hitKey && ["SPY", "QQQ", "IWM"].includes(hitKey))) {
      unitLabel = `${fmtUnitQty(apiSize)} share`;
    } else {
      const unitSym = hitKey || symRaw.replace(/-USD$/i, "") || "unit";
      unitLabel = `${fmtUnitQty(apiSize)} ${unitSym}`;
    }
  }

  const price = typeof m?.price === "number" && Number.isFinite(m.price) ? m.price : null;
  const skipSpot = hitKey === "KPEPE" || /kpepe/i.test(unitLabel);
  const spotPrice =
    !mock && !skipSpot && price !== null && contractSize !== null && contractSize > 0
      ? apiSize !== null
        ? apiSize !== 1
          ? price / apiSize
          : null
        : titleQty !== null && titleQty < 1
          ? price / titleQty
          : null
      : null;

  const unitNote =
    unitLabel && spotPrice !== null
      ? ` Each contract = ${unitLabel} (≈ ${fmtSpotPrice(spotPrice)} per ${asset}).`
      : unitLabel && contractSize === 1
        ? ` Each contract = ${unitLabel} (1:1 spot).`
        : unitLabel
          ? ` Each contract = ${unitLabel}.`
          : "";
  const description = mock ? "Simulated test contract listed by Kalshi." : `${meta?.desc ?? `Perpetual contract tracking ${asset} with no expiration date.`}${unitNote}`;
  const searchText = `${name} ${asset} ${tk} ${title} ${under} ${unitLabel} ${meta?.keywords ?? ""}`.toLowerCase();

  return {
    name,
    asset,
    unitLabel,
    unitQty: contractSize,
    contractSize,
    spotPrice,
    impliedSpot: spotPrice,
    description,
    searchText,
    news: mock ? null : (meta?.news ?? null),
  };
}

/** Translate Kalshi prediction tickers into plain-English badges, summaries, and local news queries. */
export function predDisplay(m: any, eventTitle?: string | null): PredDisplay {
  const tk = text(m?.ticker);
  const ev = text(m?.event_ticker);
  const prefix = (ev || tk).split("-")[0].toUpperCase();
  const rawName = text(m?.name);
  const plainTitle = text(eventTitle) || rawName || tk;
  const pays = text(m?.yes_pays);
  const defaultSummary = pays || "Binary contract: pays $1.00 per share if YES happens, $0.00 if NO.";

  if (SPORTS_PREFIX_RE.test(prefix) || SPORTS_PREFIX_RE.test(tk)) {
    return { badge: "", plainTitle, summary: defaultSummary, news: null };
  }
  const hit = PRED_SERIES.find(([re]) => re.test(prefix) || re.test(tk));
  if (hit) {
    return { badge: hit[1].badge, plainTitle, summary: hit[1].summary, news: hit[1].news };
  }
  return { badge: "", plainTitle, summary: defaultSummary, news: null };
}

/** Compact signed funding percentage (never raw 15-decimal floats). */
export function fmtFundingPct(rate: unknown): string {
  if (typeof rate !== "number" || !Number.isFinite(rate)) return "—";
  const pct = rate * 100;
  const abs = Math.abs(pct);
  const digits = abs > 0 && abs < 0.001 ? 5 : 4;
  if (abs === 0) return "0.0000%";
  return `${pct > 0 ? "+" : "−"}${abs.toFixed(digits)}%`;
}

export function fundingCls(rate: unknown): string {
  if (typeof rate !== "number" || !Number.isFinite(rate) || rate === 0) return "dim";
  return rate > 0 ? "up" : "down";
}

export function fundingCountdown(iso: unknown, nowMs = Date.now()): string {
  const s = text(iso);
  const at = Date.parse(s);
  if (!s || !Number.isFinite(at)) return "";
  const left = at - nowMs;
  if (left <= 0) return "now";
  const mins = Math.floor(left / 60_000);
  if (mins < 1) return "in <1m";
  if (mins < 60) return `in ${mins}m`;
  const hrs = Math.floor(mins / 60);
  const rem = mins % 60;
  return rem ? `in ${hrs}h ${rem}m` : `in ${hrs}h`;
}

export function fmtCompactUsd(v: unknown): string {
  if (typeof v !== "number" || !Number.isFinite(v)) return "—";
  const abs = Math.abs(v);
  const sign = v < 0 ? "−" : "";
  if (abs >= 1e9) return `${sign}$${(abs / 1e9).toFixed(2)}B`;
  if (abs >= 1e6) return `${sign}$${(abs / 1e6).toFixed(2)}M`;
  if (abs >= 1e3) return `${sign}$${(abs / 1e3).toFixed(1)}K`;
  return `${sign}$${abs.toFixed(2)}`;
}

export function basisPct(mark: unknown, ref: unknown): number | null {
  if (typeof mark !== "number" || typeof ref !== "number" || !Number.isFinite(mark) || !Number.isFinite(ref) || ref <= 0) return null;
  return ((mark - ref) / ref) * 100;
}

export function spreadOf(bid: unknown, ask: unknown): { abs: number; pct: number | null } | null {
  if (typeof bid !== "number" || typeof ask !== "number" || !Number.isFinite(bid) || !Number.isFinite(ask) || ask < bid) return null;
  const abs = ask - bid;
  const mid = (ask + bid) / 2;
  return { abs, pct: mid > 0 ? (abs / mid) * 100 : null };
}

export function isMockPerp(m: any): boolean {
  if (!m) return false;
  if (m.mock === true) return true;
  const tk = String(m.ticker ?? "").toLowerCase();
  const title = String(m.title ?? "").toLowerCase();
  if (tk.includes("mock") || title.includes("mock")) return true;
  if (typeof m.leverage === "number" && m.leverage <= 0) return true;
  return false;
}

export function perpCategory(m: any): PerpCategory {
  const hay = `${String(m?.ticker ?? "")} ${String(m?.underlying ?? "")} ${String(m?.title ?? "")}`.toUpperCase();
  if (/\b(BTC|ETH|SOL|XRP|DOGE|ADA|AVAX|LINK|HYPE|SUI|PEPE|LTC|BCH|UNI|AAVE|CRYPTO)\b|KXBTCPERP|KXETHPERP|KXSOLPERP|KXXRPPERP|KXHYPEPERP|KXLINKPERP/.test(hay)) return "Crypto";
  if (/\b(GOLD|XAU|SILVER|XAG|OIL|WTI|BRENT|NG|NATGAS|COPPER|PLATINUM|PAXG)\b/.test(hay)) return "Metals";
  if (/\b(SPX|US500|US2000|USTECH|NDX|DXY|EUR|JPY|GBP|FED|CPI|US10Y|SPY|QQQ|IWM)\b/.test(hay)) return "Macro";
  if (/PERP|STOCK|CORP|NVDA|AAPL|MSFT|TSLA|META|AMD|ASML|LLY|BLK|COST|GS|GEV|CAT|DE|BRK|PANW|TMO|SPOT|STX|MU/.test(hay)) return "Stocks";
  return "Other";
}

/** Integer bucket 0..20 for pure CSS width classes (zero inline style attributes). */
export function depthBucket(val: unknown, max: unknown): number {
  if (typeof val !== "number" || typeof max !== "number" || !Number.isFinite(val) || !Number.isFinite(max) || max <= 0) return 0;
  return Math.max(0, Math.min(20, Math.round((Math.max(0, val) / max) * 20)));
}

export function probBucket(yesCents: unknown): number {
  if (typeof yesCents !== "number" || !Number.isFinite(yesCents)) return 0;
  return Math.max(0, Math.min(20, Math.round((Math.max(0, Math.min(100, yesCents)) / 100) * 20)));
}

export function bookMetaBar(a: unknown, b: unknown, mode: "perp" | "pred"): HTMLElement | null {
  const l = levels(a);
  const r = levels(b);
  if (!l.length && !r.length) return null;
  const bidVol = l.reduce((s, x) => s + x.size, 0);
  const askVol = r.reduce((s, x) => s + x.size, 0);
  const tot = bidVol + askVol;
  const bidPct = tot > 0 ? Math.round((bidVol / tot) * 100) : 50;
  const bucket = depthBucket(bidVol, tot || 1);
  let spreadTxt = "Spread —";
  if (mode === "perp" && l[0] && r[0]) {
    const sp = spreadOf(l[0].price, r[0].price);
    if (sp) spreadTxt = `Spread $${sp.abs.toFixed(sp.abs < 0.1 ? 4 : 2)}${sp.pct !== null ? ` (${sp.pct.toFixed(2)}%)` : ""}`;
  } else if (mode === "pred" && l[0] && r[0]) {
    const impliedAsk = 100 - r[0].price;
    const sp = impliedAsk - l[0].price;
    if (Number.isFinite(sp)) spreadTxt = `Spread ${Math.round(sp * 10) / 10}¢ · NO bid = YES ask`;
  }
  return h(
    "div",
    { class: "k-spread-bar small" },
    h("div", { class: "k-spread-row" }, h("span", { class: "dim" }, spreadTxt), h("span", { class: "num" }, h("span", { class: "up" }, `B ${bidPct}%`), " / ", h("span", { class: "down" }, `A ${100 - bidPct}%`))),
    h("div", { class: "k-imb-track", "aria-hidden": "true" }, h("span", { class: `k-imb-fill k-dbar-${bucket}` })),
  );
}

export interface BookRowOpts {
  onPick?: (side: "left" | "right", price: number) => void;
}

/// The book's levels as one table body: two sides side by side, best first, with pure-CSS depth heat-bars.
export function bookRows(a: unknown, b: unknown, say: (p: number) => string, src: string, opts?: BookRowOpts): HTMLElement[] {
  const l = levels(a);
  const r = levels(b);
  const maxSz = Math.max(0, ...l.map((x) => x.size), ...r.map((x) => x.size));
  const cell = (x: Level | undefined, side: "left" | "right") => {
    if (!x) return [h("td", {}), h("td", {})];
    const barCls = `k-dbar k-dbar-${depthBucket(x.size, maxSz)} ${side === "left" ? "k-dbar-bid" : "k-dbar-ask"}`;
    const priceCls = `num ${side === "left" ? "up k-b-bid" : "down k-b-ask"}${opts?.onPick ? " k-book-click" : ""}`;
    const priceTd = h(
      "td",
      {
        class: priceCls,
        title: opts?.onPick ? `Click to fill limit ${say(x.price)}` : undefined,
        onclick: opts?.onPick ? () => opts.onPick!(side, x.price) : undefined,
      },
      h("span", { class: barCls, "aria-hidden": "true" }),
      num(say(x.price), src),
    );
    return [priceTd, h("td", { class: "num dim" }, num(x.size.toLocaleString("en-US", { maximumFractionDigits: 2 }), src))];
  };
  return Array.from({ length: Math.max(l.length, r.length) }, (_, i) => h("tr", {}, ...cell(l[i], "left"), ...cell(r[i], "right")));
}

export const trades = (x: unknown): Trade[] =>
  (Array.isArray(x) ? x : []).filter((t) => t && typeof t.price === "number" && typeof t.size === "number" && typeof t.at_ms === "number");

function takerCls(t: unknown): string {
  if (t === "yes" || t === "bid") return "up";
  if (t === "no" || t === "ask") return "down";
  return "dim";
}

/// The last trades, newest first: time, price, size and who took.
export function tapeRows(rows: Trade[], say: (p: number) => string, src: string, most = 12): HTMLElement[] {
  return rows.slice(0, most).map((t) => {
    const cls = takerCls(t.taker);
    return h(
      "tr",
      { "data-trade": t.id },
      h("td", { class: "dim" }, clock(new Date(t.at_ms).toISOString(), true)),
      h("td", { class: `num ${cls === "dim" ? "" : cls}`.trim() }, num(say(t.price), src)),
      h("td", { class: "num" }, num(t.size.toLocaleString("en-US", { maximumFractionDigits: 2 }), src)),
      h("td", { class: cls }, takerWords(t.taker)),
    );
  });
}

function takerWords(t: unknown): string {
  switch (t) {
    case "yes":
      return "bought YES";
    case "no":
      return "bought NO";
    case "bid":
      return "bought";
    case "ask":
      return "sold";
    default:
      return "";
  }
}
