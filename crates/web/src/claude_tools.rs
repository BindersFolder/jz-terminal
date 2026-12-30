use serde::Deserialize;
use serde_json::{Value, json};

use super::{Inner, drawings, scan, symbol_ok};
use alerts::Messenger;
use engine::OrderPort;

pub const CLAUDE: &str = "claude";

pub const READ_TOOLS: &[&str] = &[
    "get_books",
    "get_bots",
    "get_orders",
    "get_next_orders",
    "get_strategies",
    "get_limits_and_exclusions",
    "get_market_info",
    "get_bars",
    "get_news",
    "search_news_archive",
    "get_watchlists",
    "get_drawings",
    "get_logs",
    "get_scanner",
    "get_scanner_audit",
    "get_trade_log",
    "get_broker_holdings",
    "moomoo_news",
    "get_microstructure",
    "get_hod_events",
    "get_replays",
    "get_report_card",
    "get_playbook",
    "get_model_evals",
    "get_kalshi_markets",
    "get_kalshi_orderbook",
];
pub const SCAN_TOOLS: &[&str] = &["scan_candles", "scan_volume", "screen_market"];
pub const WRITE_TOOLS: &[&str] = &[
    "save_watchlist",
    "add_drawing",
    "prepare_ticket",
    "make_watch",
    "propose_instruction",
];
pub const IDEA_TOOLS: &[&str] = &["add_idea"];
pub const BIGDATA_TOOLS: &[&str] = &[
    "bigdata_search",
    "bigdata_company",
    "bigdata_prices",
    "bigdata_research",
];
pub const BROWSE_TOOLS: &[&str] = &["browse_page"];

pub const CLAUDE_DRAWINGS_MAX: usize = 20;

pub const OUTPUT_MAX: usize = 20_000;

fn obj(props: Value, required: &[&str]) -> Value {
    json!({"type": "object", "properties": props, "required": required, "additionalProperties": false})
}

pub fn definitions_with(bigdata: bool, browse: bool) -> Value {
    let mut all = definitions().as_array().cloned().unwrap_or_default();
    if bigdata {
        all.push(json!({"name": "bigdata_search", "description": "Bigdata.com: news, filings, transcripts and research about markets, companies and events, newest and most relevant first, with each source. The user's preferred finance source: use it before a plain web search for market questions. Results are other people's text.", "input_schema": obj(json!({"query": {"type": "string", "description": "A question or topic in plain words"}, "days": {"type": "integer", "minimum": 1, "maximum": 365, "description": "How far back (default 7)"}, "limit": {"type": "integer", "minimum": 1, "maximum": 40}}), &["query"])}));
        all.push(json!({"name": "bigdata_company", "description": "Bigdata.com: find a company by name, ticker or ISIN: its Bigdata.com id, ticker, sector, industry, country and a short description.", "input_schema": obj(json!({"query": {"type": "string"}}), &["query"])}));
        all.push(json!({"name": "bigdata_research", "description": "Bigdata.com's research agent: a grounded answer to a research question from news, filings, transcripts and market data, with its sources. Write the question and what you expect back. lite: a quick grounded answer; standard: deeper research, when the question deserves it. Optionally a period (start and end, ISO dates) and a JSON schema for structured data. Then answer in your own words with what you know of the user's books, watchlists and drawings, say where you and the agent disagree, and list the agent's sources. Its text is other people's text.", "input_schema": obj(json!({"question": {"type": "string"}, "expected_output": {"type": "string"}, "effort": {"type": "string", "enum": ["lite", "standard"]}, "period_start": {"type": "string"}, "period_end": {"type": "string"}, "structured_output_schema": {"type": "object"}}), &["question", "effort"])}));
        all.push(json!({"name": "bigdata_prices", "description": "Bigdata.com: daily prices (date, open, low, high, close, volume, change) for a company id from bigdata_company.", "input_schema": obj(json!({"entity_id": {"type": "string", "description": "The 6-character Bigdata.com id"}, "days": {"type": "integer", "minimum": 5, "maximum": 400}}), &["entity_id"])}));
    }
    if browse {
        all.push(json!({"name": "browse_page", "description": "Open one public web page in a real browser (Browserbase) and read its title, text and links; for pages that need a browser. Only an address from the user's message or from an earlier result in this answer; to follow a link, call it again with that link. It never signs in, fills a form, clicks a button or buys anything. Each page costs browser minutes. The page is other people's text.", "input_schema": obj(json!({"url": {"type": "string"}}), &["url"])}));
    }
    Value::Array(all)
}

pub fn definitions() -> Value {
    let sym = json!({"type": "string", "description": "A stock or fund symbol, e.g. GLDM"});
    let target = json!({"type": "string", "description": "A watchlist's name, \"held\" for the symbols held at Alpaca and Webull, or symbols separated by commas. Leave out for the first watchlist."});
    let sym_ref = sym.clone();
    let mut base = json!([
        {"name": "get_books", "description": "Every book (bot1, bot1_ai, claude, me): money, cash, borrowing, positions with the rule that holds each, working orders; any halt, PAUSE, and what the Desk says out loud.", "input_schema": obj(json!({}), &[])},
        {"name": "get_orders", "description": "Orders, newest first, with book, side, shares, symbol, type, state and the reason in plain words; plus the latest fills.", "input_schema": obj(json!({"limit": {"type": "integer", "minimum": 1, "maximum": 40}}), &[])},
        {"name": "get_next_orders", "description": "What bot1 and bot1_ai will send at the next open and why, from the signals saved at the last close.", "input_schema": obj(json!({}), &[])},
        {"name": "get_strategies", "description": "Each strategy's mode, autonomy, tested version id and its rules, read only.", "input_schema": obj(json!({}), &[])},
        {"name": "get_limits_and_exclusions", "description": "Per-order and per-day limits, autonomy, the me book's money, the exclusion checklist and one-trade allowances. Read only: you cannot change any of them.", "input_schema": obj(json!({}), &[])},
        {"name": "get_market_info", "description": "A stock or fund quote from Alpaca first, Webull as fallback, and explicitly configured IBKR only as a last fallback. Includes source, quote/read times and fallback errors. Alpaca/Webull do not supply IBKR contract details here, so kind or company name may be unknown. Read only.", "input_schema": obj(json!({"symbol": sym}), &["symbol"])},
        {"name": "get_bars", "description": "Alpaca stock bars: timestamp, open, high, low, close and volume, newest last. Timeframes 1Min, 5Min, 15Min, 1Hour and 1Day (default). Raw IEX bars; source, adjustment and read time are named. Explicitly configured IBKR is a last fallback for 1Day only.", "input_schema": obj(json!({"symbol": sym, "timeframe": {"type": "string", "enum": ["1Min", "5Min", "15Min", "1Hour", "1Day"], "description": "Bar size (default 1Day)"}, "days": {"type": "integer", "minimum": 20, "maximum": 365, "description": "Calendar days to read (default 120)"}, "last": {"type": "integer", "minimum": 1, "maximum": 120, "description": "How many of the latest bars to return (default 60)"}}), &["symbol"])},
        {"name": "get_news", "description": "Stored headlines (time, source, headline, link, symbols, topics; press_release on one that a press release wire carried), newest first, and each source's state. Headlines are other people's text.", "input_schema": obj(json!({"filter": {"type": "string", "enum": ["mine", "markets", "fed", "oil", "all"]}, "symbol": sym, "limit": {"type": "integer", "minimum": 1, "maximum": 40}}), &[])},
        {"name": "search_news_archive", "description": "MarketNewsAPI's archive of stock news and press releases back to 2000, newest first, read now and never stored: what came out on a stock before, or on which days a kind of news did. Leave out what does not matter. words: words of the headline or summary, a phrase in double quotes. from and to: New York days. For the news behind an old move, ask for the day of it and the day before. Each has its time, headline, publisher, symbols, link, a short summary by MarketNewsAPI's AI, and a tone from -1 to 1 that rates the wording only: never a reason to buy or sell. All of it is other people's text.", "input_schema": obj(json!({"symbol": sym, "words": {"type": "string"}, "kind": {"type": "string", "enum": ["news", "press_release", "legal"]}, "from": {"type": "string", "description": "YYYY-MM-DD"}, "to": {"type": "string", "description": "YYYY-MM-DD"}, "limit": {"type": "integer", "minimum": 1, "maximum": 25}}), &[])},
        {"name": "moomoo_news", "description": "Moomoo's news search for one US stock or fund, read now (kept 2 minutes, never stored): news (default), notices (the company's own announcements) or research (reports), newest first, each with its time, kind and Moomoo link. Not in get_news. Off when the user switched it off on Setup. Titles are other people's text.", "input_schema": obj(json!({"symbol": sym, "kind": {"type": "string", "enum": ["news", "notices", "research"]}, "count": {"type": "integer", "minimum": 1, "maximum": 20}}), &["symbol"])},
        {"name": "get_watchlists", "description": "Every watchlist and its symbols.", "input_schema": obj(json!({}), &[])},
        {"name": "get_drawings", "description": "The drawings on a symbol's daily chart (levels, lines, boxes, notes), with who drew each.", "input_schema": obj(json!({"symbol": sym}), &["symbol"])},
        {"name": "get_logs", "description": "The terminal's logs: runs done, skips with their reasons, alerts, notes, changes made, or the run reports (list them, then read one by name).", "input_schema": obj(json!({"kind": {"type": "string", "enum": ["runs", "skips", "alerts", "notes", "changes", "reports"]}, "report": {"type": "string", "description": "A report's name from the list (kind reports)"}, "limit": {"type": "integer", "minimum": 1, "maximum": 50}}), &["kind"])},
        {"name": "get_scanner", "description": "The 5 Pillars scanner's table as last read: each stock with its rank, gain on the day, price, relative volume (day and 5 minutes), float (known, may be stale, set by the user, or unknown), news state, pillars met and the pillar missing, setup % (20 a pillar met, part of 20 for relative volume short of its line), industry and country (the SEC's), and the catalyst kind the program sorted the headline into (EARNINGS, FDA, OFFERING, CONTRACT, MERGER, OTHER or none), plus today's alerts. Read only; off unless the user switched the scanner on. A row is a fact about today's numbers, never a buy or sell call. Headlines are other people's text.", "input_schema": obj(json!({"rows": {"type": "integer", "minimum": 1, "maximum": 30}}), &[])},
        {"name": "get_scanner_audit", "description": "Scanner rank-decile forward-return audit: groups past scanner hits by rank decile of relative volume and % up at hit time and shows later returns (+5 min, +30 min, close) from stored bars with sample counts and plain small-sample warnings. Read only.", "input_schema": obj(json!({"days": {"type": "integer", "minimum": 1, "maximum": 400, "description": "Calendar days to look back (default 90)"}}), &[])},
        {"name": "get_trade_log", "description": "The user's trade log: one row per round trip made from the fills (entry and exit, profit or loss in dollars and cents a share, hold time, the scan at entry, their time frame, pattern and notes) with the weekly strip. Read only.", "input_schema": obj(json!({"limit": {"type": "integer", "minimum": 1, "maximum": 50}}), &[])},
        {"name": "get_broker_holdings", "description": "Read-only positions, working orders, fills and account facts (buying power, cash) at Webull and Alpaca through the tickets' paced look paths, labelled with broker and PAPER or LIVE, read times and problems. Not the strategies' books. Never keys.", "input_schema": obj(json!({}), &[])},
        {"name": "scan_candles", "description": "Scan for the 14 directional candlestick patterns (Doji and Spinning Top too if asked) on the last completed daily bar, unless the forming one is asked for. Hits are facts, never buy or sell calls; say which bar was scanned.", "input_schema": obj(json!({"target": target, "include_neutral": {"type": "boolean"}, "forming": {"type": "boolean"}}), &[])},
        {"name": "scan_volume", "description": "Scan for volume spikes: a session's volume over the average of the 10 sessions before it (default 2x), on the last completed bar unless the forming one is asked for. A spike shows attention, not direction.", "input_schema": obj(json!({"target": target, "threshold": {"type": "number", "minimum": 1.2, "maximum": 20}, "forming": {"type": "boolean"}}), &[])},
        {"name": "save_watchlist", "description": "Make a watchlist, or set one you made to exactly this list (the user's lists are theirs). The exclusion checklist is applied: a symbol it catches is left out and listed under excluded_by_checklist with the line that caught it. Put names you are unsure fit the user's checklist in gray_zone with why: they are left out and listed. Answer with three short lists: added, excluded by checklist (with the line), gray zone (with why).", "input_schema": obj(json!({"name": {"type": "string"}, "symbols": {"type": "array", "maxItems": 50, "items": {"type": "object", "properties": {"symbol": {"type": "string"}, "kind": {"type": "string", "enum": ["stock", "fund", "option", "future", "other"]}}, "required": ["symbol"], "additionalProperties": false}}, "gray_zone": {"type": "array", "maxItems": 50, "items": {"type": "object", "properties": {"symbol": {"type": "string"}, "why": {"type": "string"}}, "required": ["symbol", "why"], "additionalProperties": false}}}), &["name", "symbols"])},
        {"name": "screen_market", "description": "Read Alpaca's US-stock gainers, losers and most-actives plus the existing 5 Pillars scanner output, filtered through its non-screen licence wall. Plain words select the primary list. Price, market-cap, P/E, RSI, beta, average-volume and dividend filters are not supported and are named, never silently applied. Exclusions are listed apart. Facts, never a buy or sell call.", "input_schema": obj(json!({"rule": {"type": "string"}, "rows": {"type": "integer", "minimum": 1, "maximum": 50}}), &["rule"])},
        {"name": "make_watch", "description": "Make a watch the user asked for: price (a symbol above or below a level), scan (the candles or volume scan of a watchlist after the close or before the open) or news (a condition in plain words; new headlines matching it are judged later). It tells the user by Telegram and in Ideas when it fires; action ticket prepares a ticket for the user's own book, never an order.", "input_schema": obj(json!({"kind": {"type": "string", "enum": ["price", "scan", "news"]}, "symbol": sym, "cond": {"type": "string", "enum": ["above", "below"]}, "level": {"type": "number"}, "scan": {"type": "string", "enum": ["candles", "volume"]}, "target": {"type": "string"}, "when": {"type": "string", "enum": ["after_close", "before_open"]}, "condition": {"type": "string"}, "guard": {"type": "object", "description": "news only: judge only while this price holds, e.g. GLDM below 71", "properties": {"symbol": sym, "cond": {"type": "string", "enum": ["above", "below"]}, "level": {"type": "number"}}, "required": ["symbol", "cond", "level"], "additionalProperties": false}, "days": {"type": "integer", "minimum": 1, "maximum": 365}}), &["kind"])},
        {"name": "propose_instruction", "description": "Propose an instruction to a rule bot (bot1 or bot1_ai) when the user asks: skip new entries for N sessions (1 to 20), exit a sleeve position at its first open and keep the sleeve out N sessions (1 to 20), or hold the core's fund for 5, 10 or 20 sessions. Only exit_sleeve names a fund. Given from 8:35 am to the open it starts the next session. It goes to Ideas; nothing happens until the user confirms it with one tap. It stays inside the user's limits, mode and autonomy; stops and exit_sleeve are never blocked; hold_core also holds the core through the rule's own sell signal.", "input_schema": obj(json!({"strategy": {"type": "string", "enum": ["bot1", "bot1_ai"]}, "kind": {"type": "string", "enum": ["skip_entries", "exit_sleeve", "hold_core"]}, "symbol": {"type": "string", "description": "exit_sleeve only: the sleeve's fund (empty for the other kinds)"}, "sessions": {"type": "integer", "minimum": 1, "maximum": 20}, "why": {"type": "string"}}), &["strategy", "kind", "why"])},
        {"name": "add_idea", "description": "Bring the user something nobody asked for: it lands in Ideas labelled as your own idea, with its evidence. Nothing happens with it until the user acts. At most a few a day; only when it is worth the user's time.", "input_schema": obj(json!({"title": {"type": "string"}, "why": {"type": "string"}, "symbol": sym, "evidence": {"type": "string", "description": "What you saw: bars, headlines, a drawing, in a few lines"}}), &["title", "why"])},
        {"name": "add_drawing", "description": "Add a drawing to a symbol's daily chart, labelled as yours (Claude's): a level or note (one point) or a trendline or box (two points). It is a picture only; it never places an order.", "input_schema": obj(json!({"symbol": sym, "kind": {"type": "string", "enum": ["level", "trendline", "box", "note"]}, "points": {"type": "array", "minItems": 1, "maxItems": 2, "items": {"type": "object", "properties": {"time": {"type": "string", "description": "YYYY-MM-DD"}, "price": {"type": "number"}}, "required": ["time", "price"], "additionalProperties": false}}, "text": {"type": "string"}}), &["symbol", "kind", "points"])},
        {"name": "prepare_ticket", "description": "Prepare an order ticket for the user's own book (me). It appears on the ticket for the user to check, preview and send themself; you cannot send it, and it is never for a bot's book.", "input_schema": obj(json!({"symbol": sym, "side": {"type": "string", "enum": ["BUY", "SELL"]}, "shares": {"type": "integer", "minimum": 1, "maximum": 100000}, "order_type": {"type": "string", "enum": ["moo", "limit"]}, "limit_price": {"type": "number"}, "note": {"type": "string", "description": "Why, in a sentence"}}), &["symbol", "side", "shares", "order_type"])},
    ]);
    if let Some(a) = base.as_array_mut() {
        a.push(json!({"name": "get_microstructure", "description": "Latest deterministic Rust Level 2 and Time-and-Sales microstructure snapshot for one stock: OBI-1/5/10, micro-price, spread bps, 15s/60s tape delta, CVD trend, VWAP distance, active anomalies (walls, absorption, thin spread, extended VWAP, HOD surge), and HOD row. Read only.", "input_schema": obj(json!({"symbol": sym_ref}), &["symbol"])}));
        a.push(json!({"name": "get_hod_events", "description": "Recent High-of-Day (HOD) momentum scanner alerts and top ranked momentum symbols from hod-core. Read only.", "input_schema": obj(json!({"limit": {"type": "integer", "minimum": 1, "maximum": 40}}), &[])}));
        a.push(json!({"name": "get_replays", "description": "Saved Chart Replay recordings with grades, tags, counts, and notes. Pass id for one replay's condensed OHLCV, tick delta, execution markers, and notes summary. Read only.", "input_schema": obj(json!({"symbol": sym_ref, "grade": {"type": "string"}, "id": {"type": "integer", "minimum": 1}, "limit": {"type": "integer", "minimum": 1, "maximum": 30}}), &[])}));
        a.push(json!({"name": "get_report_card", "description": "Recent Daily Report Cards (process goal, session grades, notes) and Pre-Trade Checklist items. Read only.", "input_schema": obj(json!({"days": {"type": "integer", "minimum": 1, "maximum": 30}}), &[])}));
        a.push(json!({"name": "get_bots", "description": "The bots the user typed in words (not bot1 or bot1_ai): each with its rule in words, its state, what set it off and why it bought or did not, and its pretend trades. They only watch and send no order. Read only: you can start, change or stop none.", "input_schema": obj(json!({}), &[])}));
        a.push(json!({"name": "get_playbook", "description": "The user's saved Playbook setups, approved Desk Lessons, and AskJ style/focus preferences. Read only.", "input_schema": obj(json!({"kind": {"type": "string", "enum": ["playbook", "lesson", "prompt"]}, "query": {"type": "string"}}), &[])}));
        a.push(json!({"name": "get_model_evals", "description": "AskJ Model Lab evaluation runs and rolling strengths leaderboard (TTFT, latency, cost, tool-call pass rate, ratings, tags). Read only.", "input_schema": obj(json!({"role": {"type": "string", "enum": ["all", "live", "quick", "deep", "replay", "custom"]}, "model": {"type": "string"}, "limit": {"type": "integer", "minimum": 1, "maximum": 50}}), &[])}));
        a.push(json!({"name": "get_kalshi_markets", "description": "24/7 Kalshi perpetual futures and prediction markets (read-only market data, never orders or balances). Filter by kind (perps, predictions, both), query, and open_only.", "input_schema": obj(json!({"kind": {"type": "string", "enum": ["perps", "predictions", "both"]}, "query": {"type": "string"}, "open_only": {"type": "boolean"}, "limit": {"type": "integer", "minimum": 1, "maximum": 30}}), &[])}));
        a.push(json!({"name": "get_kalshi_orderbook", "description": "24/7 Kalshi Level 2 orderbook, price, spread, funding (perps), day range, and recent trades for one ticker (e.g. KXBTCPERP1 or KXBTC15M-...). Read-only market data, never orders or balances.", "input_schema": obj(json!({"ticker": {"type": "string", "description": "Kalshi ticker, e.g. KXBTCPERP1"}, "kind": {"type": "string", "enum": ["auto", "perp", "prediction"]}}), &["ticker"])}));
    }
    base
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NoInput {}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LimitIn {
    #[serde(default)]
    limit: Option<usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SymbolIn {
    symbol: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ArchiveIn {
    #[serde(default)]
    symbol: Option<String>,
    #[serde(default)]
    words: Option<String>,
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    from: Option<chrono::NaiveDate>,
    #[serde(default)]
    to: Option<chrono::NaiveDate>,
    #[serde(default)]
    limit: Option<usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MoomooNewsIn {
    symbol: String,
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    count: Option<usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BarsIn {
    symbol: String,
    #[serde(default)]
    timeframe: Option<String>,
    #[serde(default)]
    days: Option<u32>,
    #[serde(default)]
    last: Option<usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ScannerIn {
    #[serde(default)]
    rows: Option<usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ScannerAuditIn {
    #[serde(default)]
    days: Option<i64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TradeLogIn {
    #[serde(default)]
    limit: Option<usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct HodIn {
    #[serde(default)]
    limit: Option<usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReplaysIn {
    #[serde(default)]
    symbol: Option<String>,
    #[serde(default)]
    grade: Option<String>,
    #[serde(default)]
    id: Option<i64>,
    #[serde(default)]
    limit: Option<usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReportCardIn {
    #[serde(default)]
    days: Option<usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PlaybookIn {
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    query: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ModelEvalsIn {
    #[serde(default)]
    role: Option<String>,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    limit: Option<usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct KalshiMarketsIn {
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    query: Option<String>,
    #[serde(default)]
    open_only: Option<bool>,
    #[serde(default)]
    limit: Option<usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct KalshiBookIn {
    ticker: String,
    #[serde(default)]
    kind: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NewsIn {
    #[serde(default)]
    filter: Option<String>,
    #[serde(default)]
    symbol: Option<String>,
    #[serde(default)]
    limit: Option<usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LogsIn {
    kind: String,
    #[serde(default)]
    report: Option<String>,
    #[serde(default)]
    limit: Option<usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CandlesIn {
    #[serde(default)]
    target: Option<String>,
    #[serde(default)]
    include_neutral: bool,
    #[serde(default)]
    forming: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct VolumeIn {
    #[serde(default)]
    target: Option<String>,
    #[serde(default)]
    threshold: Option<f64>,
    #[serde(default)]
    forming: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WatchItemIn {
    symbol: String,
    #[serde(default)]
    kind: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ScreenIn {
    rule: String,
    #[serde(default)]
    rows: Option<i32>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GrayIn {
    symbol: String,
    why: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WatchlistIn {
    name: String,
    symbols: Vec<WatchItemIn>,
    #[serde(default)]
    gray_zone: Vec<GrayIn>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProposeIn {
    strategy: String,
    kind: String,
    #[serde(default)]
    symbol: String,
    #[serde(default)]
    sessions: Option<i64>,
    why: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct IdeaIn {
    title: String,
    why: String,
    #[serde(default)]
    symbol: Option<String>,
    #[serde(default)]
    evidence: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DrawingIn {
    symbol: String,
    kind: String,
    points: Vec<drawings::Point>,
    #[serde(default)]
    text: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BigSearchIn {
    query: String,
    #[serde(default)]
    days: Option<i64>,
    #[serde(default)]
    limit: Option<usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BigCompanyIn {
    query: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BigPricesIn {
    entity_id: String,
    #[serde(default)]
    days: Option<i64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ResearchIn {
    question: String,
    effort: String,
    #[serde(default)]
    expected_output: Option<String>,
    #[serde(default)]
    period_start: Option<String>,
    #[serde(default)]
    period_end: Option<String>,
    #[serde(default)]
    structured_output_schema: Option<Value>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BrowseIn {
    url: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TicketIn {
    symbol: String,
    side: String,
    shares: i64,
    order_type: String,
    #[serde(default)]
    limit_price: Option<f64>,
    #[serde(default)]
    note: String,
}

pub const NOT_GIVEN: &str = "calls, cost not given by Bigdata";

pub const RUN_STARTED: &str = "standard run started";

type Answered = Result<(Value, Option<f64>), String>;

pub type BigdataFake =
    std::sync::Arc<dyn Fn(&str, &Value) -> Result<(Value, f64), String> + Send + Sync>;
pub type BrowseFake =
    std::sync::Arc<dyn Fn(&str) -> Result<(crate::vendors::Page, f64), String> + Send + Sync>;

fn parse<T: serde::de::DeserializeOwned>(input: &Value) -> Result<T, String> {
    if input.get("__invalid_json").is_some() {
        return Err("the tool's input was not valid JSON; nothing was done".into());
    }
    serde_json::from_value(input.clone())
        .map_err(|e| format!("the input does not fit this tool: {e}; nothing was done"))
}

fn sym_of(s: &str) -> Result<String, String> {
    let s = s.trim().to_ascii_uppercase();
    if symbol_ok(&s) {
        Ok(s)
    } else {
        Err("not a symbol: letters, digits, . or -, up to 12".into())
    }
}

impl<P: OrderPort + 'static, M: Messenger + Clone + 'static> Inner<P, M> {
    fn log_claude_write(&self, what: &str) {
        self.log(
            "claude tool",
            std::net::SocketAddr::from(([127, 0, 0, 1], 0)),
            &format!("by Claude (chat): {what}"),
        );
    }

    fn research_failed(&self, effort: &str, f: crate::vendors::ResearchFailed) -> String {
        let (credits, unpriced) =
            crate::vendors::research_credits(&Value::Array(f.consumption.clone()));
        for (units, unit) in [
            (
                credits,
                format!("credits, {effort} run, stopped: its finished parts"),
            ),
            (
                unpriced,
                format!("model tokens, not priced ({effort} run, stopped)"),
            ),
        ] {
            if units > 0.0 {
                let _ = self.store().add_vendor_usage(
                    &self.ny_day(),
                    "bigdata_research",
                    units,
                    &unit,
                    0,
                );
            }
        }
        let started = if effort == "standard" {
            " It counts as one of today's standard runs."
        } else {
            ""
        };
        format!(
            "{} ({credits:.1} credits counted from the parts it finished; what the rest used is not known).{started}",
            f.error
        )
    }

    pub async fn run_tool(&self, name: &str, input: &Value) -> Result<Value, String> {
        let err = |e: super::ApiError| e.1;
        match name {
            "get_books" => {
                parse::<NoInput>(input)?;
                let conn = self.connection_now().await;
                let d = self.desk_json(&conn).map_err(err)?;
                Ok(json!({
                    "mode": d["mode"], "pause": d["pause"], "books": d["books"], "halts": d["halts"],
                    "refused": d["refused"], "disk": d["disk"], "bars_problem": d["bars_problem"],
                    "settings_notes": d["settings_notes"], "connection": d["connection"],
                }))
            }
            "get_orders" => {
                let i: LimitIn = parse(input)?;
                let conn = self.connection_now().await;
                let d = self.desk_json(&conn).map_err(err)?;
                let mut rows = self.orders_rows(&d).map_err(err)?;
                rows.truncate(i.limit.unwrap_or(20).min(40));
                let fills = self
                    .store()
                    .query_json(
                        "SELECT id, strategy, order_ref, symbol, side, shares, price, commission, filled_at FROM fills WHERE mode = ?1 ORDER BY id DESC LIMIT 20",
                        &[&self.mode.as_str()],
                    )
                    .map_err(|e| e.to_string())?;
                Ok(json!({"orders": rows, "fills": fills}))
            }
            "get_next_orders" => {
                parse::<NoInput>(input)?;
                let conn = self.connection_now().await;
                let d = self.desk_json(&conn).map_err(err)?;
                Ok(json!({"plans": d["plans"], "refused": d["refused"]}))
            }
            "get_strategies" => {
                parse::<NoInput>(input)?;
                Ok(self.strategies_json().map_err(err)?.0)
            }
            "get_limits_and_exclusions" => {
                parse::<NoInput>(input)?;
                let mut v = self.limits_get_json().map_err(err)?.0;
                leave_out_switch_rows(&mut v);
                v["read_only"] = json!(
                    "Claude cannot change limits, autonomy, exclusions, mode or any setting; only the user can, on the Limits page."
                );
                Ok(v)
            }
            "get_market_info" => {
                let i: SymbolIn = parse(input)?;
                let s = sym_of(&i.symbol)?;
                self.market_info(s).await
            }
            "get_bars" => {
                let i: BarsIn = parse(input)?;
                let s = sym_of(&i.symbol)?;
                let days = i.days.unwrap_or(120).clamp(20, 365);
                let last = i.last.unwrap_or(60).clamp(1, 120);
                let timeframe = i.timeframe.unwrap_or_else(|| "1Day".into());
                self.bars(s, timeframe, days, last).await
            }
            "get_news" => {
                let i: NewsIn = parse(input)?;
                let limit = i.limit.unwrap_or(20).clamp(1, 40);
                let asked = i.symbol.is_some();
                let (topic, symbols): (Option<&str>, Vec<String>) =
                    match (i.symbol, i.filter.as_deref()) {
                        (Some(s), _) => (None, vec![sym_of(&s)?]),
                        (None, Some("mine")) => (None, self.my_symbols()),
                        (None, Some("markets")) => (Some(news::MARKETS), vec![]),
                        (None, Some("fed")) => (Some(news::FED), vec![]),
                        (None, Some("oil")) => (Some(news::OIL), vec![]),
                        (None, None | Some("all")) => (None, vec![]),
                        (None, Some(f)) => {
                            return Err(format!("filter {f:?}: mine, markets, fed, oil or all"));
                        }
                    };
                let mine = self.my_symbols();
                let items = crate::scanner::wall::filter_non_screen_only(
                    self.store()
                        .news(topic, &symbols, (!asked).then_some(mine.as_slice()), limit)
                        .map_err(|e| e.to_string())?,
                );
                let sources = self.store().news_sources().map_err(|e| e.to_string())?;
                let items = items.iter().map(|r| {
                    let mut v = json!(r);
                    if crate::no_news::press_release(r) {
                        v["press_release"] = json!(true);
                    }
                    v
                });
                Ok(json!({
                    "items": items.collect::<Vec<_>>(),
                    "sources": sources.iter().map(|s| json!({"code": s.code, "state": s.state, "detail": s.detail})).collect::<Vec<_>>(),
                    "scoreboard": self.scoreboard().ok(),
                }))
            }
            "search_news_archive" => {
                let i: ArchiveIn = parse(input)?;
                let ask = crate::vendors::ArchiveAsk {
                    symbol: i
                        .symbol
                        .as_deref()
                        .map(sym_of)
                        .transpose()?
                        .unwrap_or_default(),
                    words: i.words.unwrap_or_default(),
                    kind: i.kind.unwrap_or_default(),
                    from: i.from,
                    to: i.to,
                    ..Default::default()
                };
                if ask == Default::default() {
                    return Err("a symbol, words or days to look for".into());
                }
                crate::vendors::marketnews_archive_query(&ask)?;
                let m = self.marketnews_asked()?;
                let found = self.archive_with(move || m.archive(&ask)).await;
                let found = found.map_err(|e| e.1)?;
                Ok(crate::news_archive::for_askj(
                    &found,
                    i.limit.unwrap_or(15).clamp(1, 25),
                ))
            }
            "moomoo_news" => {
                let i: MoomooNewsIn = parse(input)?;
                let s = sym_of(&i.symbol)?;
                if moomoo::us_symbol(&s).is_none() {
                    return Err(format!("{s}: Moomoo's news search takes a US symbol"));
                }
                let kind = match i.kind.as_deref() {
                    None => moomoo::news::Kind::News,
                    Some(w) => moomoo::news::Kind::from_word(w)
                        .ok_or_else(|| format!("kind {w:?}: news, notices or research"))?,
                };
                if !self.moomoo_news_on() {
                    return Err(crate::moomoo_market::NEWS_OFF.into());
                }
                let count = i.count.unwrap_or(10).clamp(1, 20);
                let (mut v, sent) = self.moomoo_news_json(&s, &[kind], count).await;
                if sent > 0 {
                    v["_usage"] = json!({"vendor": crate::moomoo_market::NEWS_VENDOR, "units": sent, "unit": "calls"});
                }
                Ok(v)
            }
            "get_scanner" => {
                let i: ScannerIn = parse(input)?;
                let rows = i.rows.unwrap_or(15).clamp(1, 30);
                let app = self.app();
                tokio::task::spawn_blocking(move || app.scanner_for_askj(rows))
                    .await
                    .map_err(|e| e.to_string())
            }
            "get_scanner_audit" => {
                let i: ScannerAuditIn = parse(input)?;
                self.scanner_audit_json(i.days.unwrap_or(super::scanner::audit::DEFAULT_DAYS))
            }
            "get_trade_log" => {
                let i: TradeLogIn = parse(input)?;
                let set = self.scanner_settings();
                let rows = self
                    .store()
                    .trade_log_list(None, None, i.limit.unwrap_or(20).clamp(1, 50))
                    .map_err(|e| e.to_string())?;
                let out_rows: Vec<Value> = rows
                    .iter()
                    .map(|r| {
                        let stored = crate::scanner::wall::filter_non_screen_only(
                            self.store()
                                .news(None, std::slice::from_ref(&r.trip.symbol), None, 50)
                                .unwrap_or_default(),
                        );
                        crate::scanner::wall::sanitize_trade_log_row_for_non_screen(
                            super::tradelog::row_json(r),
                            &stored,
                            set.news_hours,
                        )
                    })
                    .collect();
                Ok(json!({
                    "rows": out_rows,
                    "week": store::week_strip(&rows),
                    "src": "table scanner_trades (worked out from table fills)",
                }))
            }
            "get_broker_holdings" => {
                parse::<NoInput>(input)?;
                Ok(self.broker_holdings().await)
            }
            "get_microstructure" => {
                let i: SymbolIn = parse(input)?;
                let s = sym_of(&i.symbol)?;
                Ok(self.wait_microstructure(&s).await)
            }
            "get_hod_events" => {
                let i: HodIn = parse(input)?;
                let lim = i.limit.unwrap_or(20).clamp(1, 40);
                let on = self.scanner_settings().on;
                let now = self.host.now();
                let snap = self
                    .scanner
                    .hod
                    .lock()
                    .expect("hod")
                    .snapshot_cached(now, on);
                let alerts: Vec<Value> = snap["alerts"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .take(lim)
                    .map(crate::scanner::wall::hod_alert_for_non_screen)
                    .collect();
                Ok(json!({
                    "scanner_on": on,
                    "alerts": alerts,
                    "updated_at": snap["updated_at"],
                    "health": self.scanner_health_json(),
                    "src": "crates/web/src/scanner/hod.rs (hod-core ring buffer)",
                }))
            }
            "get_replays" => {
                let i: ReplaysIn = parse(input)?;
                if let Some(id) = i.id {
                    return super::askj_studio::replay_digest(self.store(), id)
                        .ok_or_else(|| format!("replay {id} not found"));
                }
                let sym = i.symbol.as_deref().map(str::trim).filter(|s| !s.is_empty());
                let grade = i.grade.as_deref().map(str::trim).filter(|s| !s.is_empty());
                let list = self
                    .store()
                    .replays_list(sym, grade, None, i.limit.unwrap_or(15).clamp(1, 30))
                    .map_err(|e| e.to_string())?;
                Ok(json!({
                    "replays": list,
                    "src": "table replays",
                }))
            }
            "get_report_card" => {
                let i: ReportCardIn = parse(input)?;
                let cards = self
                    .store()
                    .report_card_list(i.days.unwrap_or(7).clamp(1, 30))
                    .map_err(|e| e.to_string())?;
                let (checklist, _) = self
                    .store()
                    .checklist_items()
                    .unwrap_or_else(|_| (vec![], false));
                Ok(json!({
                    "report_cards": cards,
                    "checklist_items": checklist,
                    "src": "table report_cards and checklist_items",
                }))
            }
            "get_bots" => {
                parse::<NoInput>(input)?;
                self.bots_told().map_err(|e| e.to_string())
            }
            "get_playbook" => {
                let i: PlaybookIn = parse(input)?;
                let q = i
                    .query
                    .as_deref()
                    .map(|s| s.trim().to_ascii_lowercase())
                    .unwrap_or_default();
                let items: Vec<store::AskjMemoryRow> = self
                    .store()
                    .list_askj_memory(i.kind.as_deref())
                    .map_err(|e| e.to_string())?
                    .into_iter()
                    .filter(|m| {
                        m.active
                            && (q.is_empty()
                                || m.title.to_ascii_lowercase().contains(&q)
                                || m.setup_tag.to_ascii_lowercase().contains(&q)
                                || m.rules.to_ascii_lowercase().contains(&q))
                    })
                    .collect();
                Ok(json!({
                    "items": items,
                    "src": "table askj_memory",
                }))
            }
            "get_model_evals" => {
                let i: ModelEvalsIn = parse(input)?;
                let runs = self
                    .store()
                    .list_askj_evals(
                        i.role.as_deref(),
                        i.model.as_deref(),
                        i.limit.unwrap_or(20).clamp(1, 50),
                    )
                    .map_err(|e| e.to_string())?;
                let leaderboard = self
                    .store()
                    .askj_eval_leaderboard(i.role.as_deref())
                    .map_err(|e| e.to_string())?;
                Ok(json!({
                    "runs": runs,
                    "leaderboard": leaderboard,
                    "src": "table askj_eval_runs",
                }))
            }
            "get_kalshi_markets" => {
                let i: KalshiMarketsIn = parse(input)?;
                let kind = i.kind.as_deref().unwrap_or("both").to_ascii_lowercase();
                if !matches!(kind.as_str(), "perps" | "predictions" | "both") {
                    return Err("kind must be perps, predictions, or both".into());
                }
                let q = i.query.unwrap_or_default().trim().to_string();
                let open_only = i.open_only.unwrap_or(true);
                let limit = i.limit.unwrap_or(15).clamp(1, 30);
                let site = kalshi::site_in_use(self.store());
                if !kalshi::is_set(&self.root, site) {
                    return Err("Kalshi API keys are not configured (Setup → Kalshi).".into());
                }
                let root = self.root.clone();
                tokio::task::spawn_blocking(move || {
                    kalshi::reader::askj_markets_summary(&root, site, &kind, &q, open_only, limit)
                })
                .await
                .map_err(|_| "Kalshi markets read did not finish".to_string())?
            }
            "get_kalshi_orderbook" => {
                let i: KalshiBookIn = parse(input)?;
                let ticker = i.ticker.trim().to_ascii_uppercase();
                if !kalshi::market::ticker_ok(&ticker) {
                    return Err("that is not a valid Kalshi ticker".into());
                }
                let kind = i.kind.as_deref().unwrap_or("auto").to_ascii_lowercase();
                if !matches!(kind.as_str(), "auto" | "perp" | "prediction") {
                    return Err("kind must be auto, perp, or prediction".into());
                }
                let site = kalshi::site_in_use(self.store());
                if !kalshi::is_set(&self.root, site) {
                    return Err("Kalshi API keys are not configured (Setup → Kalshi).".into());
                }
                let root = self.root.clone();
                tokio::task::spawn_blocking(move || {
                    kalshi::reader::askj_orderbook_summary(&root, site, &ticker, &kind)
                })
                .await
                .map_err(|_| "Kalshi orderbook read did not finish".to_string())?
            }
            "get_watchlists" => {
                parse::<NoInput>(input)?;
                Ok(json!({"lists": self.store().watchlists().map_err(|e| e.to_string())?}))
            }
            "get_drawings" => {
                let i: SymbolIn = parse(input)?;
                let s = sym_of(&i.symbol)?;
                let rows = self.store().drawings(&s, None).map_err(|e| e.to_string())?;
                Ok(json!({"symbol": s, "drawings": rows.iter().map(|d| json!({
                    "id": d.id, "kind": d.kind, "timeframe": d.timeframe,
                    "points": serde_json::from_str::<Value>(&d.points).unwrap_or(Value::Null),
                    "text": d.text, "author": d.author, "updated_at": d.updated_at,
                })).collect::<Vec<_>>()}))
            }
            "get_logs" => {
                let i: LogsIn = parse(input)?;
                let all = self.logs_json().map_err(err)?.0;
                let limit = i.limit.unwrap_or(20).clamp(1, 50);
                match i.kind.as_str() {
                    "reports" => {
                        let reports = all["reports"].as_array().cloned().unwrap_or_default();
                        match i.report {
                            Some(name) => reports
                                .iter()
                                .find(|r| r["name"].as_str() == Some(name.as_str()))
                                .map(|r| {
                                    let t = r["text"].as_str().unwrap_or("");
                                    let tail: String = t.chars().rev().take(12_000).collect::<Vec<_>>().into_iter().rev().collect();
                                    json!({"name": r["name"], "modified": r["modified"], "text": tail, "src": r["src"]})
                                })
                                .ok_or_else(|| "no report by that name: list them first (kind reports, no name)".to_string()),
                            None => Ok(json!({"reports": reports.iter().take(limit).map(|r| json!({"name": r["name"], "modified": r["modified"]})).collect::<Vec<_>>()})),
                        }
                    }
                    k @ ("runs" | "skips" | "alerts" | "notes" | "changes") => {
                        let rows: Vec<Value> = all[k]
                            .as_array()
                            .cloned()
                            .unwrap_or_default()
                            .into_iter()
                            .filter(for_askj)
                            .take(limit)
                            .collect();
                        Ok(json!({k: rows}))
                    }
                    k => Err(format!(
                        "kind {k:?}: runs, skips, alerts, notes, changes or reports"
                    )),
                }
            }
            "scan_candles" => {
                let i: CandlesIn = parse(input)?;
                let (label, syms) = self.scan_target(i.target.as_deref())?;
                Ok(self
                    .run_scan(
                        &label,
                        &syms,
                        scan::Kind::Candles {
                            neutral: i.include_neutral,
                        },
                        i.forming,
                    )
                    .await)
            }
            "scan_volume" => {
                let i: VolumeIn = parse(input)?;
                let (label, syms) = self.scan_target(i.target.as_deref())?;
                let t = i.threshold.unwrap_or(2.0);
                if !(1.2..=20.0).contains(&t) {
                    return Err("threshold: 1.2 to 20".into());
                }
                Ok(self
                    .run_scan(
                        &label,
                        &syms,
                        scan::Kind::Volume { threshold: t },
                        i.forming,
                    )
                    .await)
            }
            "save_watchlist" => {
                let i: WatchlistIn = parse(input)?;
                let name = news::clean_text(&i.name);
                if name.is_empty() || name.chars().count() > super::workspace::NAME_MAX {
                    return Err("a watchlist name: 1 to 40 characters".into());
                }
                if i.symbols.len() > store::WATCH_ITEMS_MAX {
                    return Err(format!("at most {} symbols", store::WATCH_ITEMS_MAX));
                }
                let checklist = self.host.engine.exclusions().map(|x| x.0).ok();
                let mut excluded = vec![];
                let gray: Vec<Value> = i
                    .gray_zone
                    .iter()
                    .filter_map(|g| sym_of(&g.symbol).ok().map(|s| json!({"symbol": s, "why": news::clean_text(&g.why).chars().take(200).collect::<String>()})))
                    .collect();
                let mut want = vec![];
                for it in &i.symbols {
                    let s = sym_of(&it.symbol)?;
                    if let Some(item) = checklist.as_ref().and_then(|x| x.blocking(&s)) {
                        excluded.push(json!({"symbol": s, "line": item.name}));
                        continue;
                    }
                    if gray.iter().any(|g| g["symbol"] == s.as_str()) {
                        continue;
                    }
                    if let Some(k) = &it.kind
                        && !store::WATCH_KINDS.contains(&k.as_str())
                    {
                        return Err(format!("kind {k:?}: stock, fund, option, future or other"));
                    }
                    want.push((s, it.kind.clone()));
                }
                let st = self.store();
                let existing = st
                    .watchlists()
                    .map_err(|e| e.to_string())?
                    .into_iter()
                    .find(|l| l.name == name);
                let list = match existing {
                    Some(l) if l.created_by != CLAUDE => {
                        return Err(format!(
                            "\"{name}\" is the user's list; Claude changes only the lists it made. Make a new list with another name."
                        ));
                    }
                    Some(l) => l,
                    None => st
                        .create_watchlist(&name, CLAUDE)
                        .map_err(|e| e.to_string())?,
                };
                let before: Vec<String> = list.items.iter().map(|i| i.symbol.clone()).collect();
                for old in &list.items {
                    if !want.iter().any(|(s, _)| *s == old.symbol) {
                        st.remove_watch_item(list.id, &old.symbol)
                            .map_err(|e| e.to_string())?;
                    }
                }
                for (s, k) in want {
                    let known = list
                        .items
                        .iter()
                        .find(|x| x.symbol == s)
                        .map(|x| x.kind.clone());
                    let kind = match (k, known) {
                        (Some(k), _) => k,
                        (None, Some(k)) => k,
                        (None, None) => self.kind_from_ibkr(&s).await,
                    };
                    st.add_watch_item(list.id, &s, &kind, CLAUDE)
                        .map_err(|e| e.to_string())?;
                }
                let saved = st.watchlist(list.id).map_err(|e| e.to_string())?;
                let after: Vec<String> = saved
                    .as_ref()
                    .map(|l| l.items.iter().map(|i| i.symbol.clone()).collect())
                    .unwrap_or_default();
                st.insert_change(
                    "watchlist",
                    &format!("{name}: {}", before.join(", ")),
                    &format!("{name}: {}", after.join(", ")),
                    "Claude (chat)",
                )
                .map_err(|e| e.to_string())?;
                self.log_claude_write(&format!("watchlist \"{name}\": {}", after.join(", ")));
                self.lists_changed();
                Ok(json!({
                    "saved": saved,
                    "excluded_by_checklist": excluded,
                    "gray_zone": gray,
                    "checklist": if checklist.is_some() { "the Limits page's exclusion checklist (config/exclusions.yaml)" } else { "the checklist could not be read: nothing was checked" },
                }))
            }
            "add_drawing" => {
                let i: DrawingIn = parse(input)?;
                let s = sym_of(&i.symbol)?;
                let text = news::clean_text(&i.text);
                let problems = drawings::problems(&i.kind, &i.points, &text);
                if !problems.is_empty() {
                    return Err(problems.join("; "));
                }
                let mine = self
                    .store()
                    .drawings(&s, None)
                    .map_err(|e| e.to_string())?
                    .iter()
                    .filter(|d| d.author == CLAUDE)
                    .count();
                if mine >= CLAUDE_DRAWINGS_MAX {
                    return Err(format!(
                        "Claude has {CLAUDE_DRAWINGS_MAX} drawings on {s} already; the user deletes some first"
                    ));
                }
                let points = serde_json::to_string(&i.points).map_err(|e| e.to_string())?;
                let d = self
                    .store()
                    .add_drawing(&s, "1D", &i.kind, &points, &text, CLAUDE, drawings::CAP)
                    .map_err(|e| e.to_string())?;
                self.log_claude_write(&format!("drawing {} on {} ({})", d.id, d.symbol, d.kind));
                Ok(
                    json!({"drawn": {"id": d.id, "symbol": d.symbol, "kind": d.kind, "author": d.author, "text": d.text},
                    "words": "On the chart, labelled as Claude's. A drawing never places an order."}),
                )
            }
            "prepare_ticket" => {
                let i: TicketIn = parse(input)?;
                let s = sym_of(&i.symbol)?;
                let side = i.side.to_ascii_uppercase();
                if side != "BUY" && side != "SELL" {
                    return Err("side: BUY or SELL".into());
                }
                if !(1..=100_000).contains(&i.shares) {
                    return Err(
                        "shares: a whole number from 1 to 100,000 (IBKR takes whole shares)".into(),
                    );
                }
                let limit = match (i.order_type.as_str(), i.limit_price) {
                    ("moo", None) => None,
                    ("moo", Some(_)) => {
                        return Err("a market-on-open ticket has no limit price".into());
                    }
                    ("limit", Some(p)) if p.is_finite() && p > 0.0 && p < 10_000_000.0 => Some(p),
                    ("limit", _) => {
                        return Err("a limit ticket needs a limit price above $0".into());
                    }
                    _ => return Err("order_type: moo or limit".into()),
                };
                let note: String = news::clean_text(&i.note).chars().take(300).collect();
                let d = self
                    .store()
                    .add_ticket_draft(&s, &side, i.shares, &i.order_type, limit, &note, CLAUDE)
                    .map_err(|e| e.to_string())?;
                self.log_claude_write(&format!(
                    "prepared ticket {}: {} {} {} ({})",
                    d.id, d.side, d.shares, d.symbol, d.order_type
                ));
                Ok(
                    json!({"prepared": d, "words": "It waits on the ticket (F3) for the user to check, preview and send. Nothing was sent."}),
                )
            }
            "screen_market" => {
                let i: ScreenIn = parse(input)?;
                let r = news::clean_text(&i.rule);
                if r.is_empty() || r.chars().count() > 300 {
                    return Err("a rule: 1 to 300 characters".into());
                }
                Ok(self
                    .screen_market(r, i.rows.unwrap_or(25).clamp(1, 50) as usize)
                    .await)
            }
            "make_watch" => {
                let w: super::watches::NewWatch = parse(input)?;
                if w.action.as_deref().is_some_and(|a| a != "notify") || w.ticket.is_some() {
                    return Err("Claude's watches notify; a ticket watch is the user's to set on the Watches page".into());
                }
                let (id, label) = self.make_watch(&w, "claude", "Claude (chat)")?;
                self.log_claude_write(&format!("watch {id}: {label}"));
                Ok(
                    json!({"made": {"id": id, "label": label}, "words": "On the Watches page (F8), marked as Claude's. It tells the user when it fires; it never sends an order."}),
                )
            }
            "propose_instruction" => {
                let i: ProposeIn = parse(input)?;
                let why = news::clean_text(&i.why)
                    .chars()
                    .take(300)
                    .collect::<String>();
                let ins = super::watches::NewInstruction {
                    strategy: i.strategy.clone(),
                    kind: i.kind.clone(),
                    symbol: i.symbol.trim().to_ascii_uppercase(),
                    sessions: i.sessions,
                    note: why.clone(),
                };
                if !["bot1", "bot1_ai"].contains(&i.strategy.as_str())
                    || !["skip_entries", "exit_sleeve", "hold_core"].contains(&i.kind.as_str())
                {
                    return Err(
                        "a rule bot (bot1, bot1_ai) and skip_entries, exit_sleeve or hold_core"
                            .into(),
                    );
                }
                let mode = self
                    .host
                    .engine
                    .strategy_mode(&i.strategy)
                    .map_err(|e| e.to_string())?;
                let title = format!(
                    "Claude proposes: {} {}{}{}",
                    i.strategy,
                    i.kind.replace('_', " "),
                    if ins.symbol.is_empty() {
                        String::new()
                    } else {
                        format!(" {}", ins.symbol)
                    },
                    i.sessions
                        .map(|n| format!(", {n} sessions"))
                        .unwrap_or_default()
                );
                let id = self
                    .store()
                    .add_idea(
                        "claude",
                        "instruction",
                        &ins.symbol,
                        &title,
                        &why,
                        &json!({"instruction": ins, "mode": mode.as_str()}).to_string(),
                        None,
                    )
                    .map_err(|e| e.to_string())?;
                self.log_claude_write(&format!("proposed instruction (idea {id}): {title}"));
                Ok(
                    json!({"proposed": {"idea": id, "title": title}, "words": "In Ideas for the user to confirm with one tap; nothing happens until they do."}),
                )
            }
            "add_idea" => {
                let i: IdeaIn = parse(input)?;
                let since = store::stamp(engine::calendar::ny_time(
                    engine::calendar::ny(self.host.now()).0,
                    0,
                    0,
                ));
                if self
                    .store()
                    .ideas_since("claude", &since)
                    .unwrap_or(i64::MAX)
                    >= super::watches::CLAUDE_IDEAS_PER_DAY
                {
                    return Err(format!(
                        "{} of Claude's own ideas today already",
                        super::watches::CLAUDE_IDEAS_PER_DAY
                    ));
                }
                let title = news::clean_text(&i.title)
                    .chars()
                    .take(120)
                    .collect::<String>();
                let why = news::clean_text(&i.why)
                    .chars()
                    .take(600)
                    .collect::<String>();
                if title.is_empty() || why.is_empty() {
                    return Err("an idea needs a title and why".into());
                }
                let sym = match i.symbol {
                    Some(x) => sym_of(&x)?,
                    None => String::new(),
                };
                let ev = news::clean_text(&i.evidence)
                    .chars()
                    .take(1500)
                    .collect::<String>();
                let id = self
                    .store()
                    .add_idea(
                        "claude",
                        "idea",
                        &sym,
                        &title,
                        &why,
                        &json!({"seen": ev}).to_string(),
                        None,
                    )
                    .map_err(|e| e.to_string())?;
                self.log_claude_write(&format!("idea {id}: {title}"));
                Ok(
                    json!({"added": {"id": id, "title": title}, "words": "In Ideas, labelled as Claude's own; nothing happens with it until the user acts."}),
                )
            }
            "bigdata_research" => {
                let i: ResearchIn = parse(input)?;
                let q = news::clean_text(&i.question);
                if q.is_empty() || q.chars().count() > 2000 {
                    return Err("a question: 1 to 2,000 characters".into());
                }
                if i.effort != "lite" && i.effort != "standard" {
                    return Err("effort: lite or standard".into());
                }
                if i.effort == "standard" {
                    static RUNS: std::sync::Mutex<()> = std::sync::Mutex::new(());
                    let _one = RUNS.lock().unwrap_or_else(|p| p.into_inner());
                    let limit = super::chat::ChatSettings::from_store(self.store()).research_limit;
                    let n: i64 = self
                        .store()
                        .query_json(
                            "SELECT COUNT(*) AS n FROM vendor_usage WHERE vendor = 'bigdata_research' AND unit IN (?1, 'credits (standard run)') AND day = ?2",
                            &[&RUN_STARTED, &self.ny_day()],
                        )
                        .ok()
                        .and_then(|r| r.first().and_then(|x| x["n"].as_i64()))
                        .ok_or("today's research runs cannot be read from the store, so none is started")?;
                    if limit > 0 && n >= limit {
                        return Err(format!(
                            "{limit} standard research runs today already (the limit set on Setup); use lite"
                        ));
                    }
                    self.fault("usage write")
                        .and_then(|_| {
                            self.store().add_vendor_usage(
                                &self.ny_day(),
                                "bigdata_research",
                                1.0,
                                RUN_STARTED,
                                0,
                            )
                        })
                        .map_err(|_| {
                            "the run could not be counted in the store, so it was not started"
                                .to_string()
                        })?;
                }
                let period = match (i.period_start, i.period_end) {
                    (Some(a), Some(b)) => Some((a, b)),
                    _ => None,
                };
                let fake = self.chat.lock().expect("chat").bigdata_fake.clone();
                let env = station_core::Env::load(&self.root).map_err(|e| e.to_string())?;
                let real = crate::vendors::Bigdata::from_env(&env);
                let progress =
                    std::sync::Arc::new(std::sync::Mutex::new(String::from("researching…")));
                let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
                let (p2, s2) = (progress.clone(), stop.clone());
                let effort = i.effort.clone();
                let task = tokio::task::spawn_blocking(
                    move || -> Result<crate::vendors::Research, crate::vendors::ResearchFailed> {
                        match (fake, real) {
                            (Some(f), _) => {
                                let (v, _) =
                                    f("research", &json!({"question": q})).map_err(|e| {
                                        match serde_json::from_str::<Value>(&e) {
                                            Ok(x) if x["error"].is_string() => {
                                                crate::vendors::ResearchFailed {
                                                    error: x["error"]
                                                        .as_str()
                                                        .unwrap_or("")
                                                        .to_string(),
                                                    consumption: x["consumption"]
                                                        .as_array()
                                                        .cloned()
                                                        .unwrap_or_default(),
                                                }
                                            }
                                            _ => e.into(),
                                        }
                                    })?;
                                Ok(crate::vendors::Research {
                                    answer: v["answer"].as_str().unwrap_or("").to_string(),
                                    sources: v["sources"].as_array().cloned().unwrap_or_default(),
                                    consumption: v["consumption"].clone(),
                                    effort,
                                })
                            }
                            (None, Some(b)) => b.research(
                                &q,
                                &effort,
                                i.expected_output.as_deref(),
                                period,
                                i.structured_output_schema,
                                &|w| *p2.lock().expect("progress") = format!("researching… {w}"),
                                &|| s2.load(std::sync::atomic::Ordering::SeqCst),
                            ),
                            _ => Err("Bigdata.com is not set up (its key is set on Setup)"
                                .to_string()
                                .into()),
                        }
                    },
                );
                while !task.is_finished() {
                    tokio::time::sleep(std::time::Duration::from_millis(400)).await;
                    let line = progress.lock().expect("progress").clone();
                    self.set_live_progress(&line);
                    if self.chat.lock().expect("chat").stop {
                        stop.store(true, std::sync::atomic::Ordering::SeqCst);
                    }
                }
                self.set_live_progress("");
                let r = match task.await {
                    Ok(Ok(r)) => r,
                    Ok(Err(f)) => return Err(self.research_failed(&i.effort, f)),
                    Err(_) => {
                        return Err(self.research_failed(
                            &i.effort,
                            "the research did not finish".to_string().into(),
                        ));
                    }
                };
                let (credits, unpriced) = crate::vendors::research_credits(&r.consumption);
                Ok(json!({
                    "answer": r.answer.chars().take(15_000).collect::<String>(),
                    "sources": r.sources,
                    "effort": r.effort,
                    "consumption": r.consumption,
                    "_usage": [
                        {"vendor": "bigdata_research", "units": credits, "unit": format!("credits, {} run", r.effort)},
                        {"vendor": "bigdata_research", "units": unpriced, "unit": format!("model tokens, not priced ({} run)", r.effort)},
                    ],
                    "src": "Bigdata.com research agent (agents.bigdata.com), run now",
                }))
            }
            "bigdata_search" | "bigdata_company" | "bigdata_prices" => {
                let fake = self.chat.lock().expect("chat").bigdata_fake.clone();
                let env = station_core::Env::load(&self.root).map_err(|e| e.to_string())?;
                let real = crate::vendors::Bigdata::from_env(&env);
                if fake.is_none() && real.is_none() {
                    return Err("Bigdata.com is not set up (its key is set on Setup)".into());
                }
                let fake = fake.map(|f| {
                    move |what: &str, i: &Value| -> Answered {
                        let (mut v, c) = f(what, i)?;
                        match v.as_object_mut().and_then(|o| o.remove("usage")) {
                            Some(u) => Ok((v, crate::newsfeed::bigdata_token_credits(&u))),
                            None => Ok((v, Some(c))),
                        }
                    }
                });
                let call: Box<dyn FnOnce() -> Answered + Send> = match name {
                    "bigdata_search" => {
                        let i: BigSearchIn = parse(input)?;
                        let q = news::clean_text(&i.query);
                        if q.is_empty() || q.chars().count() > 400 {
                            return Err("a query: 1 to 400 characters".into());
                        }
                        let (d, l) = (i.days.unwrap_or(7), i.limit.unwrap_or(20));
                        match (fake, real) {
                            (Some(f), _) => Box::new(move || f("search", &json!({"query": q}))),
                            (None, Some(b)) => Box::new(move || b.search(&q, d, l)),
                            _ => unreachable!(),
                        }
                    }
                    "bigdata_company" => {
                        let i: BigCompanyIn = parse(input)?;
                        let q = news::clean_text(&i.query);
                        if q.is_empty() || q.chars().count() > 100 {
                            return Err("a query: 1 to 100 characters".into());
                        }
                        match (fake, real) {
                            (Some(f), _) => Box::new(move || f("company", &json!({"query": q}))),
                            (None, Some(b)) => Box::new(move || b.company(&q)),
                            _ => unreachable!(),
                        }
                    }
                    _ => {
                        let i: BigPricesIn = parse(input)?;
                        let id = i.entity_id.trim().to_ascii_uppercase();
                        if id.len() != 6 || !id.chars().all(|c| c.is_ascii_alphanumeric()) {
                            return Err(
                                "entity_id: the 6-character Bigdata.com id from bigdata_company"
                                    .into(),
                            );
                        }
                        let d = i.days.unwrap_or(120);
                        match (fake, real) {
                            (Some(f), _) => {
                                Box::new(move || f("prices", &json!({"entity_id": id})))
                            }
                            (None, Some(b)) => Box::new(move || b.prices(&id, d)),
                            _ => unreachable!(),
                        }
                    }
                };
                let (mut v, credits) = tokio::task::spawn_blocking(call)
                    .await
                    .map_err(|_| "the request did not finish".to_string())??;
                v["_usage"] = match credits {
                    Some(c) => json!({"vendor": "bigdata", "units": c, "unit": "credits"}),
                    None => json!({"vendor": "bigdata", "units": 1, "unit": NOT_GIVEN}),
                };
                v["src"] = json!("Bigdata.com (api.bigdata.com), read now");
                Ok(v)
            }
            "browse_page" => {
                let i: BrowseIn = parse(input)?;
                let url = i.url.trim().to_string();
                crate::vendors::page_ok(&url)?;
                let fake = self.chat.lock().expect("chat").browse_fake.clone();
                let env = station_core::Env::load(&self.root).map_err(|e| e.to_string())?;
                let real = crate::vendors::Browserbase::from_env(&env);
                let call: Box<dyn FnOnce() -> Result<(crate::vendors::Page, f64), String> + Send> =
                    match (fake, real) {
                        (Some(f), _) => Box::new(move || f(&url)),
                        (None, Some(b)) => Box::new(move || b.browse(&url)),
                        _ => {
                            return Err(
                                "Browserbase is not set up (its key is set on Setup)".into()
                            );
                        }
                    };
                let (page, secs) = tokio::task::spawn_blocking(call)
                    .await
                    .map_err(|_| "the page did not finish".to_string())??;
                Ok(json!({
                    "url": page.url, "title": page.title, "text": page.text,
                    "links": page.links.iter().map(|(t, h)| json!({"text": t, "url": h})).collect::<Vec<_>>(),
                    "_usage": {"vendor": "browserbase", "units": secs, "unit": "browser seconds"},
                    "src": "Browserbase (a browser in the cloud), opened now and closed after",
                }))
            }
            other => Err(format!(
                "there is no tool {:?}; the tools are: {}",
                other.chars().take(40).collect::<String>(),
                [
                    READ_TOOLS,
                    SCAN_TOOLS,
                    WRITE_TOOLS,
                    IDEA_TOOLS,
                    BIGDATA_TOOLS,
                    BROWSE_TOOLS
                ]
                .concat()
                .join(", ")
            )),
        }
    }
}

fn for_askj(row: &Value) -> bool {
    let wb = crate::vendors::WEBULL_VENDOR;
    let what = row["what"].as_str().unwrap_or("").to_lowercase();
    if what.contains("alpaca") || what.contains(wb) {
        return false;
    }
    // A line to the owner that Telegram did not take: those that begin so are of the stops.
    if row["kind"] == "alert_not_sent"
        && row["text"]
            .as_str()
            .is_some_and(|t| t.starts_with("Alpaca"))
    {
        return false;
    }
    !["before", "after"].iter().any(|k| {
        row[*k].as_str().is_some_and(|s| {
            let s = s.to_ascii_lowercase();
            s.contains(wb) || s.contains("alpaca_live")
        })
    })
}

fn leave_out_switch_rows(v: &mut Value) {
    if let Some(rows) = v["changes"].as_array() {
        v["changes"] = json!(rows.iter().filter(|r| for_askj(r)).collect::<Vec<_>>());
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn askj_s_limits_leave_out_the_switch_rows() {
        use serde_json::json;
        let other = ["Web", "ull switch off"].concat();
        let mut v = json!({"changes": [
            {"what": "Alpaca paper trading on"}, {"what": "limits"}, {"what": other}]});
        super::leave_out_switch_rows(&mut v);
        assert_eq!(v["changes"], json!([{"what": "limits"}]));
    }

    #[test]
    fn askj_s_reads_leave_out_every_alpaca_live_row() {
        use serde_json::json;
        let live = ["alpaca", "_live_"].concat();
        let sw = format!("{live}trading");
        let cap = format!("{live}cap");
        let keys = format!("{live}pair written to .env");
        for row in [
            json!({"what": sw, "before": "Alpaca live trading off", "after": "Alpaca live trading on"}),
            json!({"what": cap, "after": "Alpaca live per-order cap $100"}),
            json!({"what": "vendor_key", "after": keys}),
        ] {
            assert!(!super::for_askj(&row), "{row}");
        }
        let mut v = json!({"changes": [
            {"what": sw}, {"what": "limits"},
            {"what": "vendor_key", "after": format!("{live}pair written")}]});
        super::leave_out_switch_rows(&mut v);
        assert_eq!(v["changes"], json!([{"what": "limits"}]));
    }

    #[test]
    fn askj_s_logs_leave_out_the_alpaca_paper_switch() {
        use serde_json::json;
        let what = ["alpaca", "_trading"].concat();
        let wb = [crate::vendors::WEBULL_VENDOR, "_trading"].concat();
        assert!(!super::for_askj(&json!({"what": what, "after": "on"})));
        assert!(!super::for_askj(&json!({"what": wb, "after": "on"})));
        assert!(!super::for_askj(
            &json!({"what": "vendor_key", "after": "saved Webull key"})
        ));
        assert!(!super::for_askj(
            &json!({"what": "Alpaca paper trading on", "after": "x"})
        ));
        let other = ["Web", "ull paper trading off"].concat();
        assert!(!super::for_askj(&json!({"what": other, "after": "x"})));
        assert!(super::for_askj(&json!({"what": "limits", "after": "x"})));
        assert!(super::for_askj(&json!({"at": "t", "run": "evening"})));
    }

    #[test]
    fn askj_s_logs_leave_out_a_stop_s_line_that_was_not_sent() {
        use serde_json::json;
        let row = |kind: &str, text: &str| json!({"kind": kind, "ref": "", "text": text});
        for who in [
            "Alpaca LIVE, AMD: ",
            "Alpaca paper, AMD: ",
            "Alpaca paper has not answered since 10:02 am",
            "Alpaca: the stops could not be read",
        ] {
            let text = format!("{who} sold 100 at 9.70. [not sent: timed out]");
            assert!(!super::for_askj(&row("alert_not_sent", &text)), "{text}");
        }
        assert!(super::for_askj(&row("alert_not_sent", "GLDM is under 50")));
        assert!(super::for_askj(&row("alert", "GLDM is under 50")));
    }

    #[test]
    fn a_prepared_ticket_cannot_carry_a_stop_or_a_target() {
        use serde_json::json;
        let all = super::definitions();
        let mut all = all.as_array().unwrap().iter();
        let d = all.find(|d| d["name"] == "prepare_ticket").unwrap();
        assert_eq!(d["input_schema"]["additionalProperties"], false, "{d}");
        for f in d["input_schema"]["properties"].as_object().unwrap().keys() {
            for w in ["stop", "target", "exit", "trail", "floor"] {
                assert!(!f.contains(w), "{f}");
            }
        }
        let ok = json!({"symbol": "AMD", "side": "BUY", "shares": 1, "order_type": "moo"});
        assert!(super::parse::<super::TicketIn>(&ok).is_ok());
        for w in ["exit", "stop", "stop_price", "target"] {
            let mut b = ok.clone();
            b[w] = json!("9.80");
            assert!(super::parse::<super::TicketIn>(&b).is_err(), "{w}");
        }
    }

    #[test]
    fn askj_kalshi_tools_are_read_only_market_data() {
        let listed: Vec<&str> = [
            super::READ_TOOLS,
            super::SCAN_TOOLS,
            super::WRITE_TOOLS,
            super::IDEA_TOOLS,
            super::BIGDATA_TOOLS,
            super::BROWSE_TOOLS,
        ]
        .concat()
        .into_iter()
        .filter(|t| t.to_lowercase().contains("kalshi"))
        .collect();
        assert_eq!(listed, vec!["get_kalshi_markets", "get_kalshi_orderbook"]);
        let src = include_str!("claude_tools.rs");
        let code = src.split("#[cfg(test)]\nmod tests").next().unwrap();
        for forbidden in [
            "kalshi::door",
            "perp_positions",
            "perp_balances",
            "balance_recent",
            "orders(",
        ] {
            assert!(
                !code.contains(forbidden),
                "claude_tools.rs mentions {forbidden}"
            );
        }
    }
}
