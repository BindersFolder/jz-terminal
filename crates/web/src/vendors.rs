use std::io::ErrorKind;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use station_core::{Env, secrets::Secret};

const NOWHERE: &str = "http://127.0.0.1:9";

pub fn bigdata_base(agents: bool) -> &'static str {
    static NAME: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    let name = NAME.get_or_init(|| {
        std::env::current_exe()
            .ok()?
            .file_stem()?
            .to_str()
            .map(str::to_string)
    });
    base_for(cfg!(any(test, debug_assertions)), name.as_deref(), agents)
}

pub fn base_for(test_build: bool, exe: Option<&str>, agents: bool) -> &'static str {
    if test_build || exe != Some("station") {
        NOWHERE
    } else if agents {
        "https://agents.bigdata.com"
    } else {
        "https://api.bigdata.com"
    }
}

const STREAM_NOWHERE: &str = "ws://127.0.0.1:9";

pub fn outside_base(real: &'static str) -> &'static str {
    if bigdata_base(false) == NOWHERE {
        NOWHERE
    } else {
        real
    }
}

pub fn outside_stream_base(real: &'static str) -> &'static str {
    if bigdata_base(false) == NOWHERE {
        STREAM_NOWHERE
    } else {
        real
    }
}

pub const FINNHUB: &str = "https://finnhub.io";
pub const SEC_FILES: &str = "https://www.sec.gov";
pub const SEC_DATA: &str = "https://data.sec.gov";
const FINNHUB_FILES: &str = "https://static2.finnhub.io";
const FINNHUB_MAX_BYTES: u64 = 4_000_000;
const LOGO_MAX_BYTES: u64 = 400_000;
const SEC_MAX_BYTES: u64 = 12_000_000;

fn get_json(req: ureq::Request, most: u64, hide: &[(&str, &str)]) -> Result<Value, String> {
    use std::io::Read;
    let resp = req.call().map_err(|e| quiet_hiding(e, hide))?;
    if resp.status() >= 300 {
        return Err(format!("HTTP {}", resp.status()));
    }
    let mut buf = Vec::new();
    resp.into_reader()
        .take(most + 1)
        .read_to_end(&mut buf)
        .map_err(|e| format!("not JSON: {:?}", e.kind()))?;
    if buf.len() as u64 > most {
        return Err("the answer was larger than it should be".into());
    }
    serde_json::from_slice(&buf).map_err(|_| "not JSON".to_string())
}

pub struct Finnhub {
    key: Secret,
}

impl Finnhub {
    pub fn from_env(env: &Env) -> Option<Self> {
        Some(Self {
            key: env.secret("FINNHUB_API_KEY")?,
        })
    }

    fn get(&self, path_and_query: &str) -> Result<Value, String> {
        let req = agent()
            .get(&format!("{}{path_and_query}", outside_base(FINNHUB)))
            .set("X-Finnhub-Token", self.key.expose())
            .set("user-agent", crate::newsfeed::USER_AGENT);
        get_json(req, FINNHUB_MAX_BYTES, &[(self.key.expose(), "[key]")])
            .map_err(|e| noted("finnhub", &self.key, scrub(e, &self.key)))
    }

    pub fn company_news(
        &self,
        symbol: &str,
        from: chrono::NaiveDate,
        to: chrono::NaiveDate,
    ) -> Result<Value, String> {
        if !news::finnhub::covers(symbol) {
            return Err("not a symbol Finnhub's free plan covers".into());
        }
        self.get(&format!(
            "/api/v1/company-news?symbol={symbol}&from={from}&to={to}"
        ))
    }

    pub fn market_news(&self) -> Result<Value, String> {
        self.get("/api/v1/news?category=general")
    }

    pub fn company_profile2(&self, symbol: &str) -> Result<Value, String> {
        if !news::finnhub::covers(symbol) {
            return Err("not a symbol Finnhub's free plan covers".into());
        }
        self.get(&format!("/api/v1/stock/profile2?symbol={symbol}"))
    }

    /// The company's picture, from Finnhub's own files and nowhere else.
    pub fn logo(&self, symbol: &str) -> Result<Option<Vec<u8>>, String> {
        let v = self.company_profile2(symbol)?;
        let path = (v["logo"].as_str()).and_then(|l| l.strip_prefix(FINNHUB_FILES));
        let Some(path) = path.filter(|p| p.starts_with('/')) else {
            return Ok(None);
        };
        let req = agent()
            .get(&format!("{}{path}", outside_base(FINNHUB_FILES)))
            .set("user-agent", crate::newsfeed::USER_AGENT);
        match get_bytes(req, LOGO_MAX_BYTES, &[]) {
            Ok(b) => Ok(Some(b)),
            Err(e) if e == TOO_LARGE || e.starts_with("HTTP 40") => Ok(None),
            Err(e) => Err(e),
        }
    }

    pub fn test(&self) -> Result<String, String> {
        let v = self.market_news()?;
        let n = v.as_array().map_or(0, Vec::len);
        Ok(format!(
            "Finnhub answered: {n} market headline{} on this key",
            if n == 1 { "" } else { "s" }
        ))
    }
}

fn get_bytes(req: ureq::Request, most: u64, hide: &[(&str, &str)]) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let resp = req.call().map_err(|e| quiet_hiding(e, hide))?;
    if resp.status() >= 300 {
        return Err(format!("HTTP {}", resp.status()));
    }
    let mut buf = Vec::new();
    resp.into_reader()
        .take(most + 1)
        .read_to_end(&mut buf)
        .map_err(|e| format!("reading the answer: {:?}", e.kind()))?;
    if buf.len() as u64 > most {
        return Err(TOO_LARGE.into());
    }
    Ok(buf)
}

pub const TOO_LARGE: &str = "the answer was larger than it should be";
pub const PRESS_MAX_BYTES: u64 = 2_000_000;

pub const WIREALPHA: &str = "https://api.wirealpha.com";
pub const WIREALPHA_ARTICLES: &str = "/api/v1/articles/";
pub const PRESS_PAGE: u32 = 50;

pub struct WireAlpha {
    key: Secret,
}

impl WireAlpha {
    pub fn from_env(env: &Env) -> Option<Self> {
        Some(Self {
            key: env.secret("WIREALPHA_API_KEY")?,
        })
    }

    fn get(&self, query: &str) -> Result<Vec<u8>, String> {
        let req = agent()
            .get(&format!(
                "{}{WIREALPHA_ARTICLES}?{query}",
                outside_base(WIREALPHA)
            ))
            .set("Authorization", &format!("Bearer {}", self.key.expose()))
            .set("Accept", "application/json")
            .set("user-agent", crate::newsfeed::USER_AGENT);
        get_bytes(req, PRESS_MAX_BYTES, &[(self.key.expose(), "[key]")])
            .map_err(|e| noted("wirealpha", &self.key, scrub(e, &self.key)))
    }

    pub fn articles(&self, offset: u32) -> Result<Vec<u8>, String> {
        self.get(&format!("limit={PRESS_PAGE}&offset={offset}"))
    }

    pub fn newest_release(&self) -> Result<Vec<u8>, String> {
        self.get("limit=1&source=prnewswire")
    }
}

pub const MARKETNEWS: &str = "https://api.marketnewsapi.com";
pub const MARKETNEWS_PAGE: u32 = 100;
/// Each release comes with its whole text.
pub const MARKETNEWS_MAX_BYTES: u64 = 12_000_000;

pub struct MarketNews {
    key: Secret,
}

const MARKETNEWS_WAIT: Duration = Duration::from_secs(45);
const MARKETNEWS_OPEN_WAIT: Duration = Duration::from_secs(4);
/// A search of the archive, which goes back to 2000.
const MARKETNEWS_FIND_WAIT: Duration = Duration::from_secs(15);
const MARKETNEWS_FOUND: u32 = 50;

pub fn marketnews_query(
    from: chrono::DateTime<chrono::Utc>,
    cursor: Option<&str>,
) -> Result<String, String> {
    let wires: Vec<&str> = news::marketnews::WIRES.iter().map(|w| w.0).collect();
    let mut q = format!(
        "type=press_release&sources={}&limit={MARKETNEWS_PAGE}&from={}",
        wires.join(","),
        from.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
    );
    if let Some(c) = cursor {
        q += &marketnews_cursor(c)?;
    }
    Ok(q)
}

fn marketnews_cursor(c: &str) -> Result<String, String> {
    let ok = |b: u8| b.is_ascii_alphanumeric() || b"-_.~=".contains(&b);
    if c.is_empty() || c.len() > 512 || !c.bytes().all(ok) {
        return Err("not a page MarketNewsAPI gives".into());
    }
    Ok(format!("&cursor={}", c.replace('=', "%3D")))
}

const MARKETNEWS_STREAM: &str = "wss://ws.marketnewsapi.com";
/// Each article comes a few seconds later here than on "/v1/stream", with its AI summary.
const MARKETNEWS_LIVE: &str = "/v1/stream/summaries";
pub const MARKETNEWS_CHANNELS: usize = 200;
const LIVE_CONNECT: Duration = Duration::from_secs(5);
const LIVE_TICK: Duration = Duration::from_secs(1);
/// It says something every 30 seconds.
const LIVE_QUIET: Duration = Duration::from_secs(75);
/// How often what is followed is looked at again.
const LIVE_LOOK: Duration = Duration::from_secs(10);
/// It takes 20 messages a second.
const LIVE_GAP: Duration = Duration::from_millis(70);

/// What MarketNewsAPI's live stream says.
#[derive(Debug, Clone, PartialEq)]
pub enum LiveSaid {
    /// How many tickers, phrases and publishers it follows now.
    Following(usize),
    Article(Box<Value>),
    /// The day's messages are used; it goes on after midnight UTC.
    UsedUp,
}

#[derive(Debug, Clone, PartialEq)]
pub enum LiveEnd {
    Stopped,
    Refused,
    NotIncluded,
    /// The plan's connections are all in use.
    Taken,
    Closed(String),
}

/// The windows MarketNewsAPI counts the most written about tickers over.
pub const MARKETNEWS_WINDOWS: [&str; 3] = ["1h", "24h", "7d"];

/// What to look for in the archive. Everything left out is any.
#[derive(Debug, Default, Clone, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct ArchiveAsk {
    pub symbol: String,
    /// Words of the headline or summary; a phrase in quotes.
    pub words: String,
    /// news, press_release or legal.
    pub kind: String,
    /// How the headline sounds: positive, neutral or negative.
    pub tone: String,
    /// The first and last New York day.
    pub from: Option<chrono::NaiveDate>,
    pub to: Option<chrono::NaiveDate>,
    /// Where the page before this one ended.
    pub cursor: String,
}

pub fn marketnews_archive_query(a: &ArchiveAsk) -> Result<String, String> {
    let symbol = a.symbol.trim().to_ascii_uppercase();
    // A coin's stories stand apart: among the stocks, BTC is a fund.
    let pair = symbol.contains('/').then(|| crate::crypto_pair_of(&symbol));
    let about = if pair.is_some() { "crypto" } else { "stocks" };
    let mut q = format!("category={about}&limit={MARKETNEWS_FOUND}");
    if let Some(pair) = pair {
        let pair = pair.ok_or("not a ticker")?;
        q += &format!("&tickers={}", pair.trim_end_matches("/USD"));
    } else if !symbol.is_empty() {
        if !alpaca_symbol_ok(&symbol) {
            return Err("not a ticker".into());
        }
        q += &format!("&tickers={symbol}");
        if symbol.contains('.') {
            q += &format!(",{}", symbol.replace('.', "-"));
        }
    }
    let words = a.words.trim();
    if words.chars().count() > 200 {
        return Err("200 letters at most".into());
    }
    if !words.is_empty() {
        q += "&q=";
        for b in words.bytes() {
            match b {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                    q.push(b as char);
                }
                _ => q += &format!("%{b:02X}"),
            }
        }
    }
    for (name, value, known) in [
        ("type", &a.kind, ["news", "press_release", "legal"]),
        ("sentiment", &a.tone, ["positive", "neutral", "negative"]),
    ] {
        if value.is_empty() {
            continue;
        }
        if !known.contains(&value.as_str()) {
            return Err(format!("{name}: {}", known.join(", ")));
        }
        q += &format!("&{name}={value}");
    }
    if a.from.zip(a.to).is_some_and(|(from, to)| from > to) {
        return Err("the first day is after the last".into());
    }
    let midnight = |d| engine::calendar::ny_time(d, 0, 0);
    let stamp =
        |t: chrono::DateTime<chrono::Utc>| t.to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    if let Some(d) = a.from {
        q += &format!("&from={}", stamp(midnight(d)));
    }
    if let Some(next) = a.to.and_then(|d| d.succ_opt()) {
        q += &format!(
            "&to={}",
            stamp(midnight(next) - chrono::Duration::seconds(1))
        );
    }
    if !a.cursor.is_empty() {
        q += &marketnews_cursor(&a.cursor)?;
    }
    Ok(q)
}

type LiveSocket = tungstenite::WebSocket<WsStream>;

/// Leaves the channels no longer wanted and takes the new ones. One it does not know makes it turn
/// down all of a message's, so after that each goes in a message of its own.
fn live_follow(ws: &mut LiveSocket, on: &[String], want: &[String], singly: bool) -> bool {
    let less = |a: &[String], b: &[String]| -> Vec<String> {
        a.iter().filter(|c| !b.contains(c)).cloned().collect()
    };
    let mut send = |action: &str, channels: &[String]| {
        let ask = json!({"action": action, "channels": channels});
        ws.send(tungstenite::Message::Text(ask.to_string())).is_ok()
    };
    let (gone, new) = (less(on, want), less(want, on));
    // What is left first: there is room for only so many.
    if !gone.is_empty() && !send("unsubscribe", &gone) {
        return false;
    }
    if singly {
        return new.chunks(1).all(|one| {
            std::thread::sleep(LIVE_GAP);
            send("subscribe", one)
        });
    }
    new.is_empty() || send("subscribe", &new)
}

fn marketnews_live_at(
    key: &Secret,
    url: &str,
    look: Duration,
    wanted: &dyn Fn() -> Vec<String>,
    keep: &dyn Fn() -> bool,
    said: &mut dyn FnMut(LiveSaid),
) -> LiveEnd {
    use tungstenite::Message;
    use tungstenite::client::IntoClientRequest as _;

    let closed = |words: &str| LiveEnd::Closed(words.into());
    let Ok(mut req) = url.into_client_request() else {
        return closed("the websocket address is not right");
    };
    if let Ok(ua) = crate::newsfeed::USER_AGENT.parse() {
        req.headers_mut().insert("user-agent", ua);
    }
    let Some(mut ws) = ws_open(req, LIVE_CONNECT, LIVE_TICK) else {
        return closed("no connection");
    };
    let hello = json!({"action": "auth", "api_key": key.expose()}).to_string();
    if ws.send(Message::Text(hello)).is_err() {
        return closed("the connection ended");
    }
    let mut on: Vec<String> = vec![];
    let mut looked: Option<Instant> = None;
    let (mut welcome, mut singly) = (false, false);
    let mut heard = Instant::now();
    while keep() {
        if heard.elapsed() > LIVE_QUIET {
            let _ = ws.close(None);
            return closed("it went quiet");
        }
        if welcome && looked.is_none_or(|t| t.elapsed() >= look) {
            looked = Some(Instant::now());
            let mut want = wanted();
            want.truncate(MARKETNEWS_CHANNELS);
            if want != on {
                if !live_follow(&mut ws, &on, &want, singly) {
                    return closed("the connection ended");
                }
                on = want;
                said(LiveSaid::Following(on.len()));
            }
        }
        let text = match ws.read() {
            Ok(Message::Text(t)) => t,
            Ok(Message::Close(why)) => {
                return match why.map(|w| u16::from(w.code)) {
                    Some(4001) => LiveEnd::Refused,
                    Some(4003) => LiveEnd::NotIncluded,
                    Some(4008) => LiveEnd::Taken,
                    Some(code) => LiveEnd::Closed(format!("it closed the connection ({code})")),
                    None => closed("it closed the connection"),
                };
            }
            Ok(_) => {
                heard = Instant::now();
                continue;
            }
            Err(tungstenite::Error::Io(e))
                if [ErrorKind::WouldBlock, ErrorKind::TimedOut].contains(&e.kind()) =>
            {
                continue;
            }
            Err(e) => return LiveEnd::Closed(format!("the connection ended ({})", ws_kind(&e))),
        };
        heard = Instant::now();
        let Ok(mut m) = serde_json::from_str::<Value>(&text) else {
            continue;
        };
        match (m["type"].as_str(), m["code"].as_str()) {
            (Some("welcome"), _) => welcome = true,
            (Some("article"), _) => said(LiveSaid::Article(Box::new(m["data"].take()))),
            (Some("error"), Some("ws_daily_limit")) => said(LiveSaid::UsedUp),
            (Some("error"), Some("invalid_channel")) if !singly => {
                singly = true;
                if !live_follow(&mut ws, &[], &on, singly) {
                    return closed("the connection ended");
                }
            }
            _ => {}
        }
    }
    let _ = ws.close(None);
    let _ = ws.flush();
    LiveEnd::Stopped
}

impl MarketNews {
    pub fn from_env(env: &Env) -> Option<Self> {
        Some(Self {
            key: env.secret("MARKETNEWSAPI_KEY")?,
        })
    }

    fn get(&self, path: &str, most: Duration) -> Result<Vec<u8>, String> {
        let req = agent()
            .get(&format!("{}/v1/{path}", outside_base(MARKETNEWS)))
            .timeout(most)
            .set("Authorization", &format!("Bearer {}", self.key.expose()))
            .set("Accept", "application/json")
            .set("user-agent", crate::newsfeed::USER_AGENT);
        get_bytes(req, MARKETNEWS_MAX_BYTES, &[(self.key.expose(), "[key]")])
            .map_err(|e| noted("marketnews", &self.key, scrub(e, &self.key)))
    }

    pub fn releases(
        &self,
        from: chrono::DateTime<chrono::Utc>,
        cursor: Option<&str>,
    ) -> Result<Vec<u8>, String> {
        let query = marketnews_query(from, cursor)?;
        self.get(&format!("news?{query}"), MARKETNEWS_WAIT)
    }

    /// One article, for someone who waits for it.
    pub fn article(&self, id: &str) -> Result<Vec<u8>, String> {
        let ok = |b: u8| b.is_ascii_alphanumeric() || b"-_".contains(&b);
        if id.is_empty() || id.len() > 40 || !id.bytes().all(ok) {
            return Err("not an article MarketNewsAPI gives".into());
        }
        self.get(&format!("news/{id}"), MARKETNEWS_OPEN_WAIT)
    }

    /// Follows the channels `wanted` gives, as they change, for as long as `keep` holds.
    pub fn follow(
        &self,
        wanted: &dyn Fn() -> Vec<String>,
        keep: &dyn Fn() -> bool,
        said: &mut dyn FnMut(LiveSaid),
    ) -> LiveEnd {
        let url = format!(
            "{}{MARKETNEWS_LIVE}",
            outside_stream_base(MARKETNEWS_STREAM)
        );
        marketnews_live_at(&self.key, &url, LIVE_LOOK, wanted, keep, said)
    }

    /// The tickers most written about over one of `MARKETNEWS_WINDOWS`.
    pub fn trending(&self, window: &str) -> Result<Vec<u8>, String> {
        if !MARKETNEWS_WINDOWS.contains(&window) {
            return Err("not a window MarketNewsAPI counts".into());
        }
        let path = format!("trending?window={window}&category=stocks&limit=50");
        self.get(&path, MARKETNEWS_FIND_WAIT)
    }

    pub fn archive(&self, ask: &ArchiveAsk) -> Result<Vec<u8>, String> {
        let query = marketnews_archive_query(ask)?;
        self.get(&format!("news?{query}"), MARKETNEWS_FIND_WAIT)
    }

    /// The plan's requests a day and how many are left. Not counted as one.
    pub fn usage(&self) -> Result<Vec<u8>, String> {
        self.get("usage", MARKETNEWS_WAIT)
    }
}

pub const ALPACA: &str = "https://data.alpaca.markets";
pub const ALPACA_STREAM: &str = "wss://stream.data.alpaca.markets";
pub const ALPACA_NEWS: &str = "/v1beta1/news";
pub const ALPACA_MOVERS: &str = "/v1beta1/screener/stocks/movers";
pub const ALPACA_ACTIVES: &str = "/v1beta1/screener/stocks/most-actives";
pub const ALPACA_SNAPSHOTS: &str = "/v2/stocks/snapshots";
pub const ALPACA_BARS: &str = "/v2/stocks/bars";
pub const ALPACA_TRADES: &str = "/v2/stocks/trades";
pub const ALPACA_CRYPTO_QUOTES: &str = "/v1beta3/crypto/us/latest/quotes";
pub const ALPACA_CRYPTO_BARS: &str = "/v1beta3/crypto/us/bars";
pub const ALPACA_CRYPTO_SNAPSHOTS: &str = "/v1beta3/crypto/us/snapshots";
pub const ALPACA_TOP: u32 = 50;
pub const ALPACA_SNAPSHOT_MAX: usize = 50;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlpacaPath {
    News,
    Movers,
    Actives,
    Snapshots,
    Bars,
    Trades,
    CryptoQuotes,
    CryptoBars,
    CryptoSnapshots,
}

impl AlpacaPath {
    pub fn path(self) -> &'static str {
        match self {
            AlpacaPath::News => ALPACA_NEWS,
            AlpacaPath::Movers => ALPACA_MOVERS,
            AlpacaPath::Actives => ALPACA_ACTIVES,
            AlpacaPath::Snapshots => ALPACA_SNAPSHOTS,
            AlpacaPath::Bars => ALPACA_BARS,
            AlpacaPath::Trades => ALPACA_TRADES,
            AlpacaPath::CryptoQuotes => ALPACA_CRYPTO_QUOTES,
            AlpacaPath::CryptoBars => ALPACA_CRYPTO_BARS,
            AlpacaPath::CryptoSnapshots => ALPACA_CRYPTO_SNAPSHOTS,
        }
    }
}

/// The query for one pair's latest quote: BTC/USD, its slash written %2F.
pub fn alpaca_crypto_query(pair: &str) -> Result<String, String> {
    if !alpaca::spec::crypto_symbol_ok(pair) {
        return Err("not an Alpaca coin pair such as BTC/USD; not asked".into());
    }
    Ok(format!("symbols={}", pair.replace('/', "%2F")))
}

pub fn alpaca_crypto_snapshots_query(pairs: &[String]) -> Result<String, String> {
    if pairs.is_empty()
        || pairs.len() > ALPACA_SNAPSHOT_MAX
        || !pairs.iter().all(|p| alpaca::spec::crypto_symbol_ok(p))
    {
        return Err(format!(
            "1 to {ALPACA_SNAPSHOT_MAX} Alpaca coin pairs such as BTC/USD; not asked"
        ));
    }
    let joined = pairs
        .iter()
        .map(|p| p.replace('/', "%2F"))
        .collect::<Vec<_>>()
        .join(",");
    Ok(format!("symbols={joined}"))
}

pub fn alpaca_crypto_bars_query(
    pair: &str,
    timeframe: &str,
    start: chrono::DateTime<chrono::Utc>,
    end: chrono::DateTime<chrono::Utc>,
    limit: usize,
    sort: &str,
) -> Result<String, String> {
    if !alpaca::spec::crypto_symbol_ok(pair)
        || !ALPACA_TIMEFRAMES.contains(&timeframe)
        || start > end
        || !["asc", "desc"].contains(&sort)
    {
        return Err("not an Alpaca crypto pair, timeframe or date range this program asks".into());
    }
    Ok(format!(
        "symbols={}&timeframe={timeframe}&start={}&end={}&limit={}&sort={sort}",
        pair.replace('/', "%2F"),
        start.to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        end.to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        limit.clamp(1, 10_000)
    ))
}

pub fn alpaca_symbol_ok(s: &str) -> bool {
    (1..=10).contains(&s.len())
        && s.chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '.')
}

pub fn alpaca_overnight_query(symbols: &[String]) -> Result<String, String> {
    alpaca_snapshots_query(symbols, "overnight")
}

pub fn alpaca_snapshots_query(symbols: &[String], feed: &str) -> Result<String, String> {
    if symbols.is_empty()
        || symbols.len() > ALPACA_SNAPSHOT_MAX
        || !symbols.iter().all(|s| alpaca_symbol_ok(s))
        || !["iex", "sip", "overnight"].contains(&feed)
    {
        return Err(format!(
            "1 to {ALPACA_SNAPSHOT_MAX} symbols of capitals, digits or a dot, and a known feed; not asked"
        ));
    }
    Ok(format!("symbols={}&feed={feed}", symbols.join(",")))
}

pub const ALPACA_TIMEFRAMES: [&str; 5] = ["1Min", "5Min", "15Min", "1Hour", "1Day"];

pub fn alpaca_bars_query_feed(
    timeframe: &str,
    start: chrono::DateTime<chrono::Utc>,
    end: chrono::DateTime<chrono::Utc>,
    limit: usize,
    feed: &str,
    sort: &str,
) -> Result<String, String> {
    if !ALPACA_TIMEFRAMES.contains(&timeframe)
        || start > end
        || !["iex", "sip"].contains(&feed)
        || !["asc", "desc"].contains(&sort)
    {
        return Err("not an Alpaca timeframe, feed or date range this program asks".into());
    }
    let adj = if timeframe == "1Day" { "split" } else { "raw" };
    Ok(format!(
        "timeframe={timeframe}&start={}&end={}&limit={}&adjustment={adj}&feed={feed}&sort={sort}",
        start.to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        end.to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        limit.clamp(1, 10_000)
    ))
}

pub fn alpaca_trades_query_feed(
    start: chrono::DateTime<chrono::Utc>,
    end: chrono::DateTime<chrono::Utc>,
    limit: usize,
    feed: &str,
    sort: &str,
) -> Result<String, String> {
    if start > end || !["iex", "sip"].contains(&feed) || !["asc", "desc"].contains(&sort) {
        return Err("not an Alpaca feed, sort or date range this program asks".into());
    }
    Ok(format!(
        "start={}&end={}&limit={}&feed={feed}&sort={sort}",
        start.to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        end.to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        limit.clamp(1, 10_000)
    ))
}

pub fn alpaca_sip_denied(err: &str) -> bool {
    let low = err.to_ascii_lowercase();
    low.contains("subscription does not permit")
        || low.contains("insufficient subscription")
        || low.contains("not enabled")
        || low.contains("403")
        || low.contains("405")
}
pub const ALPACA_DAYS: i64 = 3;
const ALPACA_STREAM_CONNECT: Duration = Duration::from_secs(10);
const ALPACA_STREAM_QUIET: Duration = Duration::from_secs(90);
const ALPACA_STREAM_PING: Duration = Duration::from_secs(30);
const ALPACA_STREAM_TICK: Duration = Duration::from_secs(1);

#[derive(Debug, Clone, PartialEq)]
pub enum AlpacaStreamEvent {
    Subscribed {
        all: bool,
        symbols: Vec<String>,
    },
    News {
        items: Vec<news::alpaca::Item>,
        unread: usize,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum AlpacaStreamEnd {
    Stopped,
    Refused(String),
    NotIncluded(String),
    LimitExceeded(String),
    Closed(String),
}

pub fn alpaca_token_ok(t: &str) -> bool {
    (1..=512).contains(&t.len())
        && t.chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_+/=".contains(c))
}

pub fn alpaca_query(
    limit: u32,
    start: chrono::DateTime<chrono::Utc>,
    token: Option<&str>,
) -> Result<String, String> {
    let mut q = format!(
        "limit={}&sort=desc&include_content=true&start={}",
        limit.clamp(1, PRESS_PAGE),
        start.format("%Y-%m-%dT%H:%M:%SZ")
    );
    if let Some(t) = token {
        if !alpaca_token_ok(t) {
            return Err("Alpaca's page token was not a token's shape; not asked".into());
        }
        q += "&page_token=";
        for c in t.chars() {
            match c {
                '+' => q += "%2B",
                '/' => q += "%2F",
                '=' => q += "%3D",
                c => q.push(c),
            }
        }
    }
    Ok(q)
}

pub fn alpaca_symbols_query(
    limit: u32,
    start: chrono::DateTime<chrono::Utc>,
    symbols: &[String],
    token: Option<&str>,
) -> Result<String, String> {
    if symbols.is_empty()
        || symbols.len() > ALPACA_SNAPSHOT_MAX
        || !symbols.iter().all(|s| alpaca_symbol_ok(s))
    {
        return Err(format!(
            "1 to {ALPACA_SNAPSHOT_MAX} symbols of capitals, digits or a dot; not asked"
        ));
    }
    let mut q = alpaca_query(limit, start, token)?;
    q += "&symbols=";
    q += &symbols.join(",");
    Ok(q)
}

pub struct AlpacaLive {
    id: Secret,
    secret: Secret,
}

impl AlpacaLive {
    pub fn from_env(env: &Env) -> Option<Self> {
        Some(Self {
            id: env.secret("ALPACA_LIVE_KEY_ID")?,
            secret: env.secret("ALPACA_LIVE_SECRET_KEY")?,
        })
    }

    pub fn trading_keys(&self) -> Result<alpaca::Keys, String> {
        alpaca::Keys::new(self.id.expose(), self.secret.expose())
    }

    /// The live keys as a market data client: a live crypto order is priced through them.
    pub fn into_data(self) -> Alpaca {
        Alpaca {
            id: self.id,
            secret: self.secret,
        }
    }
}

pub struct Alpaca {
    id: Secret,
    secret: Secret,
}

impl Alpaca {
    pub fn from_env(env: &Env) -> Option<Self> {
        Some(Self {
            id: env.secret("ALPACA_KEY_ID")?,
            secret: env.secret("ALPACA_SECRET_KEY")?,
        })
    }

    pub fn market_from_env(env: &Env) -> Option<Self> {
        Self::from_env(env).or_else(|| AlpacaLive::from_env(env).map(AlpacaLive::into_data))
    }

    pub(crate) fn stream_keys(&self) -> (&str, &str) {
        (self.id.expose(), self.secret.expose())
    }

    pub fn stream_stock_address(feed: &str) -> String {
        let news = Self::stream_address();
        let base = news.strip_suffix(AlpacaPath::News.path()).unwrap_or(&news);
        format!("{base}/v2/{feed}")
    }

    pub fn trading_keys(&self) -> Result<alpaca::Keys, String> {
        alpaca::Keys::new(self.id.expose(), self.secret.expose())
    }

    pub fn address(query: &str) -> String {
        Self::address_at(AlpacaPath::News, query)
    }

    pub fn address_at(path: AlpacaPath, query: &str) -> String {
        format!("{}{}?{query}", outside_base(ALPACA), path.path())
    }

    pub fn stream_address() -> String {
        format!("{}{ALPACA_NEWS}", outside_stream_base(ALPACA_STREAM))
    }

    pub fn stream(
        &self,
        fallback_symbols: &[String],
        known: &dyn Fn() -> Vec<String>,
        keep: &dyn Fn() -> bool,
        on_event: &mut dyn FnMut(AlpacaStreamEvent),
    ) -> AlpacaStreamEnd {
        alpaca_stream_at(
            self,
            &Self::stream_address(),
            fallback_symbols,
            ALPACA_STREAM_QUIET,
            known,
            keep,
            on_event,
        )
    }

    fn get(&self, query: &str) -> Result<Vec<u8>, String> {
        self.get_at(AlpacaPath::News, query)
    }

    fn get_at(&self, path: AlpacaPath, query: &str) -> Result<Vec<u8>, String> {
        let req = agent()
            .get(&Self::address_at(path, query))
            .set("APCA-API-KEY-ID", self.id.expose())
            .set("APCA-API-SECRET-KEY", self.secret.expose())
            .set("Accept", "application/json")
            .set("user-agent", crate::newsfeed::USER_AGENT);
        let hide = [
            (self.id.expose(), "[key]"),
            (self.secret.expose(), "[secret]"),
        ];
        get_bytes(req, PRESS_MAX_BYTES, &hide)
            .map_err(|e| noted("alpaca", &self.id, scrub(scrub(e, &self.secret), &self.id)))
    }

    pub fn news(
        &self,
        start: chrono::DateTime<chrono::Utc>,
        token: Option<&str>,
    ) -> Result<Vec<u8>, String> {
        self.get(&alpaca_query(PRESS_PAGE, start, token)?)
    }

    pub fn news_for_symbols(
        &self,
        start: chrono::DateTime<chrono::Utc>,
        symbols: &[String],
        token: Option<&str>,
    ) -> Result<Vec<u8>, String> {
        self.get(&alpaca_symbols_query(PRESS_PAGE, start, symbols, token)?)
    }

    pub fn newest(&self, start: chrono::DateTime<chrono::Utc>) -> Result<Vec<u8>, String> {
        self.get(&alpaca_query(1, start, None)?)
    }

    pub fn movers(&self) -> Result<Vec<u8>, String> {
        self.get_at(AlpacaPath::Movers, &format!("top={ALPACA_TOP}"))
    }

    pub fn most_actives(&self) -> Result<Vec<u8>, String> {
        self.get_at(AlpacaPath::Actives, &format!("by=volume&top={ALPACA_TOP}"))
    }

    pub fn overnight_snapshots(&self, symbols: &[String]) -> Result<Vec<u8>, String> {
        self.get_at(AlpacaPath::Snapshots, &alpaca_overnight_query(symbols)?)
    }

    /// Alpaca's latest crypto quote for one pair (its US crypto feed).
    pub fn crypto_quote(&self, pair: &str) -> Result<Vec<u8>, String> {
        self.get_at(AlpacaPath::CryptoQuotes, &alpaca_crypto_query(pair)?)
    }

    pub fn crypto_snapshots(&self, pairs: &[String]) -> Result<Vec<u8>, String> {
        self.get_at(
            AlpacaPath::CryptoSnapshots,
            &alpaca_crypto_snapshots_query(pairs)?,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn crypto_bars(
        &self,
        pair: &str,
        timeframe: &str,
        start: chrono::DateTime<chrono::Utc>,
        end: chrono::DateTime<chrono::Utc>,
        limit: usize,
        sort: &str,
        page_token: Option<&str>,
    ) -> Result<(Vec<u8>, Option<String>), String> {
        let mut query = alpaca_crypto_bars_query(pair, timeframe, start, end, limit, sort)?;
        if let Some(tok) = page_token.filter(|t| !t.is_empty() && alpaca_token_ok(t)) {
            query.push_str("&page_token=");
            query.push_str(tok);
        }
        let bytes = self.get_at(AlpacaPath::CryptoBars, &query)?;
        let next = serde_json::from_slice::<serde_json::Value>(&bytes)
            .ok()
            .and_then(|v| v["next_page_token"].as_str().map(str::to_string));
        Ok((alpaca_bars_body(pair, &bytes)?, next))
    }

    pub fn snapshots_with_feed(&self, symbols: &[String], feed: &str) -> Result<Vec<u8>, String> {
        self.get_at(
            AlpacaPath::Snapshots,
            &alpaca_snapshots_query(symbols, feed)?,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn bars_with_feed(
        &self,
        symbol: &str,
        timeframe: &str,
        start: chrono::DateTime<chrono::Utc>,
        end: chrono::DateTime<chrono::Utc>,
        limit: usize,
        feed: &str,
        sort: &str,
        page_token: Option<&str>,
    ) -> Result<(Vec<u8>, Option<String>), String> {
        if !alpaca_symbol_ok(symbol) {
            return Err("not an Alpaca stock symbol; not asked".into());
        }
        let mut query = format!(
            "symbols={symbol}&{}",
            alpaca_bars_query_feed(timeframe, start, end, limit, feed, sort)?
        );
        if let Some(tok) = page_token.filter(|t| !t.is_empty() && alpaca_token_ok(t)) {
            query.push_str("&page_token=");
            query.push_str(tok);
        }
        let bytes = self.get_at(AlpacaPath::Bars, &query)?;
        let next = serde_json::from_slice::<serde_json::Value>(&bytes)
            .ok()
            .and_then(|v| v["next_page_token"].as_str().map(str::to_string));
        Ok((alpaca_bars_body(symbol, &bytes)?, next))
    }

    #[allow(clippy::too_many_arguments)]
    pub fn trades_with_feed(
        &self,
        symbol: &str,
        start: chrono::DateTime<chrono::Utc>,
        end: chrono::DateTime<chrono::Utc>,
        limit: usize,
        feed: &str,
        sort: &str,
        page_token: Option<&str>,
    ) -> Result<(Vec<u8>, Option<String>), String> {
        if !alpaca_symbol_ok(symbol) {
            return Err("not an Alpaca stock symbol; not asked".into());
        }
        let mut query = format!(
            "symbols={symbol}&{}",
            alpaca_trades_query_feed(start, end, limit, feed, sort)?
        );
        if let Some(tok) = page_token.filter(|t| !t.is_empty() && alpaca_token_ok(t)) {
            query.push_str("&page_token=");
            query.push_str(tok);
        }
        let bytes = self.get_at(AlpacaPath::Trades, &query)?;
        let next = serde_json::from_slice::<serde_json::Value>(&bytes)
            .ok()
            .and_then(|v| v["next_page_token"].as_str().map(str::to_string));
        Ok((alpaca_trades_body(symbol, &bytes)?, next))
    }
}

fn alpaca_symbol_map_body(symbol: &str, bytes: &[u8], key: &str) -> Result<Vec<u8>, String> {
    let v: serde_json::Value =
        serde_json::from_slice(bytes).map_err(|_| "Alpaca's answer was not JSON".to_string())?;
    let rows = if v[key][symbol].is_null() {
        serde_json::json!([])
    } else {
        v[key][symbol].clone()
    };
    let out = serde_json::json!({ "symbol": symbol, key: rows });
    Ok(out.to_string().into_bytes())
}

fn alpaca_bars_body(symbol: &str, bytes: &[u8]) -> Result<Vec<u8>, String> {
    alpaca_symbol_map_body(symbol, bytes, "bars")
}

fn alpaca_trades_body(symbol: &str, bytes: &[u8]) -> Result<Vec<u8>, String> {
    alpaca_symbol_map_body(symbol, bytes, "trades")
}

fn alpaca_stream_at(
    a: &Alpaca,
    url: &str,
    fallback_symbols: &[String],
    quiet: Duration,
    known: &dyn Fn() -> Vec<String>,
    keep: &dyn Fn() -> bool,
    on_event: &mut dyn FnMut(AlpacaStreamEvent),
) -> AlpacaStreamEnd {
    use std::net::{TcpStream, ToSocketAddrs};
    use tungstenite::Message;
    use tungstenite::client::IntoClientRequest as _;

    let scrub_both = |s: &str| {
        hide(
            &hide(s, a.secret.expose(), "[secret]"),
            a.id.expose(),
            "[key]",
        )
    };
    let Ok(mut req) = url.into_client_request() else {
        return AlpacaStreamEnd::Closed("the websocket address is not right".into());
    };
    if let Ok(ua) = crate::newsfeed::USER_AGENT.parse() {
        req.headers_mut().insert("user-agent", ua);
    }
    let host = req.uri().host().unwrap_or("").to_string();
    let port = req
        .uri()
        .port_u16()
        .unwrap_or(if req.uri().scheme_str() == Some("ws") {
            80
        } else {
            443
        });
    let Some(addr) = (host.as_str(), port)
        .to_socket_addrs()
        .ok()
        .and_then(|mut x| x.next())
    else {
        return AlpacaStreamEnd::Closed("no connection (address)".into());
    };
    let tcp = match TcpStream::connect_timeout(&addr, ALPACA_STREAM_CONNECT) {
        Ok(s) => s,
        Err(e) => return AlpacaStreamEnd::Closed(format!("no connection ({:?})", e.kind())),
    };
    let _ = tcp.set_read_timeout(Some(ALPACA_STREAM_TICK));
    let _ = tcp.set_write_timeout(Some(ALPACA_STREAM_CONNECT));
    let Ok(probe) = tcp.try_clone() else {
        return AlpacaStreamEnd::Closed("no connection (clone)".into());
    };
    let shake_from = Instant::now();
    let mut shake = ws_connect_capped(req, tcp);
    let (mut ws, _) = match loop {
        match shake {
            Err(tungstenite::HandshakeError::Interrupted(mid)) => {
                if !keep() {
                    return AlpacaStreamEnd::Stopped;
                }
                if shake_from.elapsed() > ALPACA_STREAM_CONNECT {
                    return AlpacaStreamEnd::Closed("no connection (handshake)".into());
                }
                shake = mid.handshake();
            }
            done => break done,
        }
    } {
        Ok(pair) => pair,
        Err(tungstenite::HandshakeError::Failure(tungstenite::Error::Http(r))) => {
            let code = r.status().as_u16();
            let words = format!("HTTP {code}");
            if code == 401 || code == 403 {
                let _ = noted("alpaca", &a.id, words.clone());
                return AlpacaStreamEnd::Refused(words);
            }
            if code == 402 {
                return AlpacaStreamEnd::NotIncluded(words);
            }
            return AlpacaStreamEnd::Closed(words);
        }
        Err(tungstenite::HandshakeError::Failure(e)) => {
            return AlpacaStreamEnd::Closed(format!("no connection ({})", ws_kind(&e)));
        }
        Err(_) => return AlpacaStreamEnd::Closed("no connection (handshake)".into()),
    };
    let _ = probe.set_read_timeout(Some(ALPACA_STREAM_TICK));

    let started = Instant::now();
    let mut heard = Instant::now();
    let mut last_ping = Instant::now();
    let mut auth_sent = false;
    let mut subscribed = false;
    let mut tried_bounded = false;
    while keep() {
        if !subscribed && started.elapsed() > ALPACA_STREAM_CONNECT {
            let _ = ws.close(None);
            return AlpacaStreamEnd::Closed("Alpaca's news stream did not finish starting".into());
        }
        if heard.elapsed() > quiet {
            let _ = ws.close(None);
            return AlpacaStreamEnd::Closed("Alpaca's news stream went quiet".into());
        }
        if subscribed && last_ping.elapsed() >= ALPACA_STREAM_PING {
            if ws.send(Message::Ping(Vec::new())).is_err() {
                return AlpacaStreamEnd::Closed("stream closed".into());
            }
            last_ping = Instant::now();
        }
        let msg = match ws.read() {
            Ok(m) => m,
            Err(tungstenite::Error::Io(e))
                if e.kind() == ErrorKind::WouldBlock || e.kind() == ErrorKind::TimedOut =>
            {
                continue;
            }
            Err(tungstenite::Error::Capacity(_)) => {
                let _ = ws.close(None);
                return AlpacaStreamEnd::Closed(TOO_LARGE.into());
            }
            Err(e) => {
                return AlpacaStreamEnd::Closed(format!("stream closed ({})", ws_kind(&e)));
            }
        };
        heard = Instant::now();
        match msg {
            Message::Ping(p) => {
                let _ = ws.send(Message::Pong(p));
            }
            Message::Pong(_) | Message::Binary(_) | Message::Frame(_) => {}
            Message::Close(_) => return AlpacaStreamEnd::Closed("stream closed".into()),
            Message::Text(t) => {
                if t.len() as u64 > PRESS_MAX_BYTES {
                    let _ = ws.close(None);
                    return AlpacaStreamEnd::Closed(TOO_LARGE.into());
                }
                let Ok(v) = serde_json::from_str::<Value>(&t) else {
                    let _ = ws.close(None);
                    return AlpacaStreamEnd::Closed("not JSON".into());
                };
                let has_news = v
                    .as_array()
                    .is_some_and(|arr| arr.iter().any(|x| x["T"] == "n"));
                let syms = if has_news { known() } else { Vec::new() };
                let Ok(sr) = news::alpaca::read_stream(&v, &syms) else {
                    let _ = ws.close(None);
                    return AlpacaStreamEnd::Closed("not a stream frame".into());
                };
                if let Some((code, raw_msg)) = sr.error {
                    let clean = scrub_both(&raw_msg);
                    let low = clean.to_ascii_lowercase();
                    if code == 405 && !tried_bounded {
                        tried_bounded = true;
                        let list = news::alpaca::stream_symbols(fallback_symbols);
                        let sub = json!({"action": "subscribe", "news": list});
                        if ws.send(Message::Text(sub.to_string())).is_err() {
                            return AlpacaStreamEnd::Closed("stream closed".into());
                        }
                        continue;
                    }
                    let _ = ws.close(None);
                    if code == 401 || code == 402 || low.contains("auth failed") {
                        let words = format!("HTTP 401 ({clean})");
                        let _ = noted("alpaca", &a.id, words.clone());
                        return AlpacaStreamEnd::Refused(words);
                    }
                    if code == 406 {
                        return AlpacaStreamEnd::LimitExceeded(format!("stream code 406: {clean}"));
                    }
                    if code == 405
                        || code == 408
                        || code == 409
                        || low.contains("insufficient subscription")
                        || low.contains("not enabled")
                    {
                        return AlpacaStreamEnd::NotIncluded(format!(
                            "stream code {code}: {clean}"
                        ));
                    }
                    return AlpacaStreamEnd::Closed(format!("stream code {code}: {clean}"));
                }
                if sr.authenticated && !subscribed {
                    auth_sent = true;
                    let sub = json!({"action": "subscribe", "news": ["*"]});
                    if ws.send(Message::Text(sub.to_string())).is_err() {
                        return AlpacaStreamEnd::Closed("stream closed".into());
                    }
                } else if sr.connected && !auth_sent {
                    auth_sent = true;
                    let auth = json!({
                        "action": "auth",
                        "key": a.id.expose(),
                        "secret": a.secret.expose(),
                    });
                    if ws.send(Message::Text(auth.to_string())).is_err() {
                        return AlpacaStreamEnd::Closed("stream closed".into());
                    }
                }
                if let Some(list) = sr.subscribed {
                    subscribed = true;
                    let all = list.iter().any(|s| s == "*");
                    on_event(AlpacaStreamEvent::Subscribed { all, symbols: list });
                }
                if !sr.items.is_empty() || sr.unread > 0 {
                    on_event(AlpacaStreamEvent::News {
                        items: sr.items,
                        unread: sr.unread,
                    });
                }
            }
        }
    }
    let _ = ws.close(None);
    AlpacaStreamEnd::Stopped
}

pub const WEBULL_VENDOR: &str = "webull";

pub struct Webull {
    app_key: Secret,
    app_secret: Secret,
}

impl Webull {
    pub fn from_env(env: &Env) -> Option<Self> {
        Some(Self {
            app_key: env.secret("WEBULL_APP_KEY")?,
            app_secret: env.secret("WEBULL_APP_SECRET")?,
        })
    }

    pub fn trading_keys(&self) -> Result<webull::Keys, String> {
        webull::Keys::new(self.app_key.expose(), self.app_secret.expose())
    }
}

pub const WEBULL_LIVE_VENDOR: &str = "webull-live";

pub struct WebullLive {
    app_key: Secret,
    app_secret: Secret,
}

impl WebullLive {
    pub fn from_env(env: &Env) -> Option<Self> {
        Some(Self {
            app_key: env.secret("WEBULL_LIVE_APP_KEY")?,
            app_secret: env.secret("WEBULL_LIVE_APP_SECRET")?,
        })
    }

    pub fn trading_keys(&self) -> Result<webull::Keys, String> {
        webull::Keys::live(self.app_key.expose(), self.app_secret.expose())
    }
}

impl std::fmt::Debug for WebullLive {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("WebullLive([hidden])")
    }
}

impl std::fmt::Display for WebullLive {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Webull live keys [hidden]")
    }
}

pub fn email_ok(e: &str) -> bool {
    let Some((user, host)) = e.split_once('@') else {
        return false;
    };
    (6..=100).contains(&e.len())
        && !user.is_empty()
        && host.contains('.')
        && !host.starts_with('.')
        && !host.ends_with('.')
        && e.chars()
            .all(|c| c.is_ascii_alphanumeric() || "@._+-".contains(c))
}

pub fn email_masked(e: &str) -> String {
    let (user, host) = e.split_once('@').unwrap_or((e, ""));
    let first = |s: &str| s.chars().next().map(String::from).unwrap_or_default();
    let end = host.rsplit_once('.').map_or("", |x| x.1);
    format!("{}•••@{}•.{end}", first(user), first(host))
}

pub const SEC_PER_SECOND: usize = 2;
pub const SEC_PER_MINUTE: usize = 60;
/// How long nothing at all is asked of the SEC after it refuses (a 403, a
/// 429 or its "Request Rate Threshold Exceeded" page).
pub const SEC_BLOCK: Duration = Duration::from_secs(15 * 60);
const SEC_TURN_MOST: Duration = Duration::from_secs(120);
pub const SEC_NOT_ASKED: &str = "not asked: the SEC refused this program a short while ago";
pub const SEC_PACE_FULL: &str =
    "not asked: this program's own SEC pace stayed full for two minutes";
pub const SEC_RATE_PAGE: &str = "the SEC's rate-limit page (Request Rate Threshold Exceeded)";
pub const SEC_BAD_PATH: &str = "not asked: not an SEC address this program makes";
const SEC_RATE_TITLE: &str = "sec.gov | request rate threshold exceeded";
const SEC_RATE_PAGE_MAX: usize = 16 * 1024;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Turn {
    Go,
    Wait(Duration),
    Blocked(Duration),
}

pub trait GateClock {
    fn now(&self) -> Instant;
    fn sleep(&self, d: Duration);
}

struct RealClock;

impl GateClock for RealClock {
    fn now(&self) -> Instant {
        Instant::now()
    }
    fn sleep(&self, d: Duration) {
        std::thread::sleep(d);
    }
}

#[derive(Debug)]
struct GateState {
    sent: std::collections::VecDeque<Instant>,
    blocked_until: Option<Instant>,
    probe: Probe,
    count: u64,
    #[cfg(test)]
    log: Vec<Instant>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Probe {
    None,
    Due,
    Out(Instant),
}

pub const SEC_PROBE_MOST: Duration = Duration::from_secs(60);

#[derive(Debug)]
pub struct SecGate {
    s: std::sync::Mutex<GateState>,
}

pub static SEC_GATE: SecGate = SecGate::new();

impl Default for SecGate {
    fn default() -> Self {
        Self::new()
    }
}

impl SecGate {
    pub const fn new() -> Self {
        Self {
            s: std::sync::Mutex::new(GateState {
                sent: std::collections::VecDeque::new(),
                blocked_until: None,
                probe: Probe::None,
                count: 0,
                #[cfg(test)]
                log: Vec::new(),
            }),
        }
    }

    fn state(&self) -> std::sync::MutexGuard<'_, GateState> {
        self.s.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn reserve(&self, now: Instant) -> Turn {
        let mut s = self.state();
        let now = s.sent.back().map_or(now, |last| now.max(*last));
        if let Some(until) = s.blocked_until {
            if now < until {
                return Turn::Blocked(until - now);
            }
            s.blocked_until = None;
            s.probe = Probe::Due;
        }
        if let Probe::Out(at) = s.probe {
            if now.duration_since(at) < SEC_PROBE_MOST {
                return Turn::Wait(Duration::from_secs(1));
            }
            s.probe = Probe::None;
        }
        let minute = Duration::from_secs(60);
        while s
            .sent
            .front()
            .is_some_and(|t| now.duration_since(*t) >= minute)
        {
            s.sent.pop_front();
        }
        if s.sent.len() >= SEC_PER_MINUTE {
            return Turn::Wait(s.sent[0] + minute - now);
        }
        let second = Duration::from_secs(1);
        let n = s.sent.len();
        if n >= SEC_PER_SECOND {
            let t = s.sent[n - SEC_PER_SECOND];
            if now.duration_since(t) < second {
                return Turn::Wait(t + second - now);
            }
        }
        s.sent.push_back(now);
        s.count += 1;
        if s.probe == Probe::Due {
            s.probe = Probe::Out(now);
        }
        #[cfg(test)]
        s.log.push(now);
        Turn::Go
    }

    pub fn settle(&self) {
        let mut s = self.state();
        if matches!(s.probe, Probe::Out(_)) {
            s.probe = Probe::None;
        }
    }

    pub fn block(&self, now: Instant, for_: Duration) {
        let mut s = self.state();
        let until = now + for_;
        s.blocked_until = Some(s.blocked_until.map_or(until, |u| u.max(until)));
    }

    pub fn blocked_for(&self, now: Instant) -> Option<Duration> {
        self.state()
            .blocked_until
            .filter(|u| *u > now)
            .map(|u| u - now)
    }

    pub fn sent(&self) -> u64 {
        self.state().count
    }

    pub fn pass(&self, clock: &dyn GateClock) -> Result<(), String> {
        let start = clock.now();
        loop {
            match self.reserve(clock.now()) {
                Turn::Go => return Ok(()),
                Turn::Blocked(_) => return Err(SEC_NOT_ASKED.into()),
                Turn::Wait(d) => {
                    if clock.now().duration_since(start) + d > SEC_TURN_MOST {
                        return Err(SEC_PACE_FULL.into());
                    }
                    clock.sleep(d);
                }
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SecHost {
    Files,
    Data,
}

pub fn sec_path_ok(path: &str) -> bool {
    path.starts_with('/')
        && path.len() <= 300
        && !path.contains("..")
        && !path.contains("//")
        && path
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "/._-?=&".contains(c))
}

pub fn sec_refused(status: u16, body: &[u8]) -> bool {
    status == 403 || status == 429 || (status >= 400 && sec_rate_page(body))
}

fn sec_rate_page(body: &[u8]) -> bool {
    if body.len() > SEC_RATE_PAGE_MAX {
        return false;
    }
    let page = String::from_utf8_lossy(body).to_ascii_lowercase();
    let page = page.trim_start();
    if !(page.starts_with("<!doctype html") || page.starts_with("<html")) {
        return false;
    }
    page.split_once("<title>")
        .and_then(|(_, rest)| rest.split_once("</title>"))
        .is_some_and(|(t, _)| t.split_whitespace().collect::<Vec<_>>().join(" ") == SEC_RATE_TITLE)
}

pub struct Sec {
    email: String,
    agent_line: String,
    gate: &'static SecGate,
}

pub const SEC_TICKERS_MAX: u64 = 4_000_000;
pub const SEC_FEED_MAX: u64 = 2_000_000;
pub const SEC_INDEX_MAX: u64 = 256 * 1024;
pub const SEC_XML_MAX: u64 = 1_000_000;
pub const SEC_EXHIBIT_MAX: u64 = 512 * 1024;

impl Sec {
    pub fn new(email: &str) -> Option<Self> {
        Self::with_gate(email, &SEC_GATE)
    }

    pub fn with_gate(email: &str, gate: &'static SecGate) -> Option<Self> {
        email_ok(email).then(|| Self {
            email: email.to_string(),
            agent_line: format!("{} {email}", crate::newsfeed::USER_AGENT),
            gate,
        })
    }

    fn send(&self, host: SecHost, path: &str, most: u64) -> Result<(Vec<u8>, bool), String> {
        use std::io::Read;
        if !sec_path_ok(path) {
            return Err(SEC_BAD_PATH.into());
        }
        self.gate.pass(&RealClock)?;
        struct Settle(&'static SecGate);
        impl Drop for Settle {
            fn drop(&mut self) {
                self.0.settle();
            }
        }
        let _settle = Settle(self.gate);
        let base = outside_base(match host {
            SecHost::Files => SEC_FILES,
            SecHost::Data => SEC_DATA,
        });
        let req = agent()
            .get(&format!("{base}{path}"))
            .set("user-agent", &self.agent_line);
        let hid = [(self.email.as_str(), EMAIL_MARK)];
        let resp = match req.call() {
            Ok(r) => r,
            Err(ureq::Error::Status(code, r)) => {
                let mut body = Vec::new();
                let _ = r.into_reader().take(ERROR_MAX_BYTES).read_to_end(&mut body);
                if sec_refused(code, &body) {
                    self.gate.block(Instant::now(), SEC_BLOCK);
                    if code != 403 && code != 429 {
                        return Err(SEC_RATE_PAGE.into());
                    }
                }
                return Err(hide(
                    &sec_words(&format!("HTTP {code}")),
                    &self.email,
                    EMAIL_MARK,
                ));
            }
            Err(e) => {
                return Err(hide(
                    &sec_words(&quiet_hiding(e, &hid)),
                    &self.email,
                    EMAIL_MARK,
                ));
            }
        };
        if resp.status() >= 300 {
            return Err(format!("HTTP {}", resp.status()));
        }
        let mut buf = Vec::new();
        resp.into_reader()
            .take(most + 1)
            .read_to_end(&mut buf)
            .map_err(|_| "the answer could not be read".to_string())?;
        let cut = buf.len() as u64 > most;
        buf.truncate(most as usize);
        Ok((buf, cut))
    }

    fn json(&self, host: SecHost, path: &str, most: u64) -> Result<Value, String> {
        let (b, cut) = self.send(host, path, most)?;
        if cut {
            return Err("the answer was larger than it should be".into());
        }
        serde_json::from_slice(&b).map_err(|_| "not JSON".to_string())
    }

    fn text(&self, path: &str, most: u64) -> Result<String, String> {
        let (b, cut) = self.send(SecHost::Files, path, most)?;
        if cut {
            return Err("the answer was larger than it should be".into());
        }
        Ok(news::edgar::text_of(&b))
    }

    pub fn tickers(&self) -> Result<Value, String> {
        self.json(
            SecHost::Files,
            "/files/company_tickers.json",
            SEC_TICKERS_MAX,
        )
    }

    pub fn tickers_exchange(&self) -> Result<Value, String> {
        self.json(
            SecHost::Files,
            "/files/company_tickers_exchange.json",
            SEC_TICKERS_MAX,
        )
    }

    pub fn concept(&self, cik: u64, tag: &str) -> Result<Value, String> {
        self.json(
            SecHost::Data,
            &crate::scanner::sec::concept_path(cik, tag),
            SEC_MAX_BYTES,
        )
    }

    pub fn taxonomy_concept(&self, cik: u64, taxonomy: &str, tag: &str) -> Result<Value, String> {
        self.json(
            SecHost::Data,
            &crate::scanner::sec::taxonomy_concept_path(cik, taxonomy, tag),
            SEC_MAX_BYTES,
        )
    }

    pub fn submissions(&self, cik: u64) -> Result<Value, String> {
        self.json(
            SecHost::Data,
            &news::sec::submissions_path(cik),
            SEC_MAX_BYTES,
        )
    }

    pub fn latest(&self, start: u32) -> Result<String, String> {
        let (b, cut) = self.send(
            SecHost::Files,
            &news::edgar::latest_path(start),
            SEC_FEED_MAX,
        )?;
        if cut {
            return Err("the answer was larger than it should be".into());
        }
        Ok(news::edgar::latin1(&b))
    }

    pub fn filing_headers(&self, cik: u64, acc: &str) -> Result<String, String> {
        let p = news::edgar::headers_path(cik, acc).ok_or(SEC_BAD_PATH)?;
        self.text(&p, SEC_INDEX_MAX)
    }

    pub fn document(
        &self,
        cik: u64,
        acc: &str,
        name: &str,
        most: u64,
    ) -> Result<(String, bool), String> {
        let p = news::edgar::doc_path(cik, acc, name).ok_or(SEC_BAD_PATH)?;
        let (b, cut) = self.send(SecHost::Files, &p, most)?;
        Ok((news::edgar::text_of(&b), cut))
    }
}

pub fn sec_words(e: &str) -> String {
    if let Some(rest) = e.strip_prefix("HTTP ") {
        let code: String = rest.chars().take_while(char::is_ascii_digit).collect();
        return format!("HTTP {code}");
    }
    for fixed in [SEC_NOT_ASKED, SEC_PACE_FULL, SEC_RATE_PAGE, SEC_BAD_PATH] {
        if e == fixed {
            return fixed.to_string();
        }
    }
    if let Some(kind) = e
        .strip_prefix("no connection (")
        .and_then(|k| k.strip_suffix(')'))
        && !kind.is_empty()
        && kind.chars().all(|c| c.is_ascii_alphabetic() || c == ' ')
    {
        return e.to_string();
    }
    for fixed in ["no connection", "not JSON", "the answer was larger"] {
        if e.starts_with(fixed) {
            return fixed.to_string();
        }
    }
    "the answer could not be read".into()
}

pub fn may_have_billed(e: &str) -> bool {
    e.starts_with("HTTP 5")
        || e.starts_with("not JSON")
        || e == "the search did not finish"
        || ["Network Error", "Bad Status", "Bad Header"]
            .iter()
            .any(|k| e == format!("no connection ({k})"))
}
const BROWSERBASE: &str = "https://api.browserbase.com";
pub const PAGE_TEXT_MAX: usize = 15_000;
pub const BROWSE_MAX: Duration = Duration::from_secs(60);

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(45))
        .redirects(0)
        .build()
}

type Refusal = (&'static str, String, String);
static REFUSED: std::sync::Mutex<Vec<Refusal>> = std::sync::Mutex::new(Vec::new());

fn noted(vendor: &'static str, key: &Secret, e: String) -> String {
    if e.starts_with("HTTP 401") || e.starts_with("HTTP 403") {
        REFUSED
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push((vendor, e.clone(), key_id(key)));
    }
    e
}

fn take_refused() -> Vec<Refusal> {
    std::mem::take(&mut *REFUSED.lock().unwrap_or_else(|p| p.into_inner()))
}

pub fn refusals_for(env: Option<&Env>) -> Vec<(&'static str, String)> {
    let Some(env) = env else {
        return Vec::new();
    };
    take_refused()
        .into_iter()
        .filter(|(vendor, _, id)| refused_key_is_current(env, vendor, id))
        .map(|(vendor, why, _)| (vendor, why))
        .collect()
}

pub fn key_id(key: &Secret) -> String {
    station_core::version::version_id(&json!(key.expose()))
}

pub fn refused_key_is_current(env: &Env, vendor: &str, id: &str) -> bool {
    let field = match vendor {
        "bigdata" => "BIGDATA_API_KEY",
        "browserbase" => "BROWSERBASE_API_KEY",
        "finnhub" => "FINNHUB_API_KEY",
        "wirealpha" => "WIREALPHA_API_KEY",
        "marketnews" => "MARKETNEWSAPI_KEY",
        "alpaca" => "ALPACA_KEY_ID",
        "webull" => "WEBULL_APP_KEY",
        _ => return false,
    };
    env.secret(field).is_some_and(|k| key_id(&k) == id)
}

fn scrub(text: String, key: &Secret) -> String {
    let k = key.expose();
    if k.len() >= 4 {
        text.replace(k, "[key]")
    } else {
        text
    }
}

pub(crate) type WsStream = tungstenite::stream::MaybeTlsStream<std::net::TcpStream>;
pub(crate) type WsConnect = Result<
    (
        tungstenite::WebSocket<WsStream>,
        tungstenite::handshake::client::Response,
    ),
    tungstenite::HandshakeError<tungstenite::ClientHandshake<WsStream>>,
>;

#[allow(clippy::result_large_err)]
pub(crate) fn ws_connect_capped(
    req: tungstenite::handshake::client::Request,
    tcp: std::net::TcpStream,
) -> WsConnect {
    let limit = Some(PRESS_MAX_BYTES as usize);
    let cfg = tungstenite::protocol::WebSocketConfig {
        max_message_size: limit,
        max_frame_size: limit,
        ..Default::default()
    };
    tungstenite::client_tls_with_config(req, tcp, Some(cfg), None)
}

/// A price stream's socket: the first of the host's addresses that answers, its handshake over
/// within `wait`, a read giving up after `tick`. None where any of that fails.
pub(crate) fn ws_open(
    req: tungstenite::handshake::client::Request,
    wait: Duration,
    tick: Duration,
) -> Option<tungstenite::WebSocket<WsStream>> {
    use std::net::{TcpStream, ToSocketAddrs as _};
    let uri = req.uri();
    let tls = uri.scheme_str() == Some("wss");
    let port = uri.port_u16().unwrap_or(if tls { 443 } else { 80 });
    let mut addrs = (uri.host()?, port).to_socket_addrs().ok()?;
    let tcp = addrs.find_map(|a| TcpStream::connect_timeout(&a, wait).ok())?;
    let _ = tcp.set_read_timeout(Some(tick));
    let _ = tcp.set_write_timeout(Some(wait));
    let from = Instant::now();
    let mut shake = ws_connect_capped(req, tcp);
    loop {
        match shake {
            Err(tungstenite::HandshakeError::Interrupted(mid)) if from.elapsed() <= wait => {
                shake = mid.handshake();
            }
            done => return done.ok().map(|(ws, _)| ws),
        }
    }
}

fn ws_kind(e: &tungstenite::Error) -> String {
    match e {
        tungstenite::Error::Io(io) => format!("{:?}", io.kind()),
        tungstenite::Error::ConnectionClosed | tungstenite::Error::AlreadyClosed => "closed".into(),
        tungstenite::Error::Tls(_) => "TLS".into(),
        tungstenite::Error::Http(r) => format!("HTTP {}", r.status().as_u16()),
        tungstenite::Error::Url(_) => "its address".into(),
        tungstenite::Error::Protocol(_) => "protocol".into(),
        _ => "other".into(),
    }
}

pub const EMAIL_MARK: &str = "[email]";
const ERROR_MAX_BYTES: u64 = 64 * 1024;

fn quiet_key(e: ureq::Error, key: &Secret) -> String {
    scrub(quiet_hiding(e, &[(key.expose(), "[key]")]), key)
}

fn quiet_hiding(e: ureq::Error, hide: &[(&str, &str)]) -> String {
    match e {
        ureq::Error::Status(code, r) => {
            use std::io::Read;
            let mut body = Vec::new();
            let _ = r.into_reader().take(ERROR_MAX_BYTES).read_to_end(&mut body);
            status_words(code, &body, hide)
        }
        ureq::Error::Transport(t) => format!("no connection ({})", t.kind()),
    }
}

pub fn status_words(code: u16, body: &[u8], hide: &[(&str, &str)]) -> String {
    let v: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
    let words: String = v["message"]
        .as_str()
        .or(v["error"].as_str())
        .unwrap_or("")
        .chars()
        .filter(|c| !c.is_control())
        .collect();
    let words = hide.iter().fold(words, |w, (s, m)| self::hide(&w, s, m));
    let kind = words.chars().take(120).collect::<String>();
    format!("HTTP {code} {kind}").trim().to_string()
}

pub fn hide(text: &str, secret: &str, mark: &str) -> String {
    if secret.len() < 4 {
        return text.to_string();
    }
    let mut forms = vec![secret.to_string()];
    if secret.contains('@') {
        for at in ["%40", "&#64;", "&#x40;"] {
            forms.push(secret.replace('@', at));
        }
    }
    forms.iter().fold(text.to_string(), |t, f| {
        let (low, f) = (t.to_ascii_lowercase(), f.to_ascii_lowercase());
        let mut out = String::with_capacity(t.len());
        let mut last = 0;
        for (i, _) in low.match_indices(&f) {
            out.push_str(&t[last..i]);
            out.push_str(mark);
            last = i + f.len();
        }
        out.push_str(&t[last..]);
        out
    })
}

pub struct Bigdata {
    key: Secret,
}

impl Bigdata {
    pub fn from_env(env: &Env) -> Option<Self> {
        Some(Self {
            key: env.secret("BIGDATA_API_KEY")?,
        })
    }

    fn post(&self, path: &str, body: Value) -> Result<Value, String> {
        agent()
            .post(&format!("{}{path}", bigdata_base(false)))
            .set("X-API-KEY", self.key.expose())
            .set("content-type", "application/json")
            .send_json(body)
            .map_err(|e| noted("bigdata", &self.key, quiet_key(e, &self.key)))?
            .into_json()
            .map_err(|e| format!("not JSON: {}", e.kind()))
    }

    pub fn test(&self) -> Result<(), String> {
        agent()
            .get(&format!("{}/v1/subscription/quotas", bigdata_base(false)))
            .set("X-API-KEY", self.key.expose())
            .call()
            .map(|_| ())
            .map_err(|e| quiet_key(e, &self.key))
    }

    pub fn search(
        &self,
        text: &str,
        days: i64,
        limit: usize,
    ) -> Result<(Value, Option<f64>), String> {
        let v = self.post(
            "/v1/search",
            search_body(text, days, limit, chrono::Utc::now()),
        )?;
        let results: Vec<Value> = v["results"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .iter()
            .map(|r| {
                let chunk = r["chunks"][0]["text"].as_str().unwrap_or("");
                json!({
                    "headline": news::clean_text(r["headline"].as_str().unwrap_or("")),
                    "published_at": r["timestamp"],
                    "source": r["source"]["name"],
                    "url": r["url"].as_str().and_then(|u| news::safe_link(u, None)),
                    "text": news::clean_text(chunk).chars().take(600).collect::<String>(),
                    "sentiment": r["chunks"][0]["sentiment"],
                })
            })
            .collect();
        Ok((json!({"results": results}), credits(&v["usage"])))
    }

    pub fn news_search(&self, body: Value) -> Result<Value, String> {
        self.post("/v1/search", body)
    }

    pub fn company(&self, query: &str) -> Result<(Value, Option<f64>), String> {
        let v = self.post("/v1/knowledge-graph/companies", company_body(query))?;
        let results: Vec<Value> = v["results"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .iter()
            .take(10)
            .map(|r| {
                json!({
                    "id": r["id"], "name": r["name"], "ticker": r["ticker"], "type": r["type"],
                    "country": r["country"], "sector": r["sector"], "industry": r["industry"],
                    "description": news::clean_text(r["description"].as_str().unwrap_or("")).chars().take(400).collect::<String>(),
                })
            })
            .collect();
        Ok((json!({"results": results}), credits(&v["usage"])))
    }

    pub fn prices(&self, entity: &str, days: i64) -> Result<(Value, Option<f64>), String> {
        let v = self.post(
            "/v1/price/daily/query",
            prices_body(entity, days, chrono::Utc::now().date_naive()),
        )?;
        let r = &v["results"][0];
        Ok((
            json!({"fields": r["fields"], "rows": r["values"], "errors": v["errors"]}),
            credits(&v["usage"]),
        ))
    }
}

pub fn company_body(query: &str) -> Value {
    json!({"query": query})
}

pub fn prices_body(entity: &str, days: i64, end: chrono::NaiveDate) -> Value {
    let start = end - chrono::Duration::days(days.clamp(5, 400));
    json!({
        "identifier": {"type": "rp_entity_id", "value": entity},
        "date_range": {"start": start.to_string(), "end": end.to_string()},
    })
}

pub fn search_body(
    text: &str,
    days: i64,
    limit: usize,
    end: chrono::DateTime<chrono::Utc>,
) -> Value {
    let start = end - chrono::Duration::days(days.clamp(1, 365));
    json!({
        "search_mode": "fast",
        "response_detail": "standard",
        "query": {"text": text, "filters": {"timestamp": {
            "start": start.to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
            "end": end.to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        }}, "max_chunks": limit.clamp(1, 40)},
    })
}

pub fn news_body(
    text: &str,
    end: chrono::DateTime<chrono::Utc>,
    days: i64,
    limit: usize,
    web_only: bool,
) -> Value {
    let start = end - chrono::Duration::days(days.clamp(1, 30));
    let mut filters = json!({"timestamp": {
        "start": start.to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        "end": end.to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
    }});
    if web_only {
        filters["tier"] = json!({"mode": "INCLUDE", "values": ["web"]});
    } else {
        filters["document_type"] = json!({"mode": "INCLUDE", "values": [{"type": "NEWS"}]});
    }
    json!({
        "search_mode": "fast",
        "response_detail": "standard",
        "query": {"text": text, "filters": filters, "max_chunks": limit.clamp(1, 40)},
    })
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct Research {
    pub answer: String,
    pub sources: Vec<Value>,
    pub consumption: Value,
    pub effort: String,
}

#[derive(Debug, Clone)]
pub struct ResearchFailed {
    pub error: String,
    pub consumption: Vec<Value>,
}

impl From<String> for ResearchFailed {
    fn from(error: String) -> Self {
        Self {
            error,
            consumption: vec![],
        }
    }
}

pub fn audit_consumption(m: &Value) -> Vec<Value> {
    fn find(v: &Value, depth: u8, out: &mut Vec<Value>) {
        if let Some(a) = v.get("consumption").and_then(Value::as_array) {
            out.extend(a.iter().cloned());
            return;
        }
        if depth == 0 {
            return;
        }
        for x in v.as_object().into_iter().flat_map(|o| o.values()) {
            if x.is_object() {
                find(x, depth - 1, out);
            }
        }
    }
    let mut out = vec![];
    find(m, 2, &mut out);
    out
}

pub fn research_max(effort: &str) -> Duration {
    if effort == "standard" {
        Duration::from_secs(600)
    } else {
        Duration::from_secs(240)
    }
}

impl Bigdata {
    #[allow(clippy::too_many_arguments)]
    pub fn research(
        &self,
        question: &str,
        effort: &str,
        expected: Option<&str>,
        period: Option<(String, String)>,
        schema: Option<Value>,
        progress: &dyn Fn(&str),
        stop: &dyn Fn() -> bool,
    ) -> Result<Research, ResearchFailed> {
        let mut search = json!({});
        if let Some((a, b)) = period {
            search["query_filters"] = json!({"period": {"start": a, "end": b}});
        }
        let mut body = json!({
            "message": question,
            "research_effort": effort,
            "model_name": "base",
            "persistence_mode": "disabled",
            "tools_configs": {"search": search, "python_code_execution": {"enabled": true, "chart_generation_enabled": false}},
        });
        if let Some(e) = expected {
            body["expected_output"] = json!(e);
        }
        if let Some(sc) = schema {
            body["structured_output_schema"] = sc;
        }
        let a = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(20))
            .timeout_read(Duration::from_secs(120))
            .redirects(0)
            .build();
        let resp = a
            .post(&format!("{}/v1/research-agent", bigdata_base(true)))
            .set("X-API-Key", self.key.expose())
            .set("content-type", "application/json")
            .set("accept", "text/event-stream")
            .send_json(body)
            .map_err(|e| noted("bigdata", &self.key, quiet_key(e, &self.key)))?;
        let started = Instant::now();
        let mut out = Research {
            answer: String::new(),
            sources: vec![],
            consumption: Value::Null,
            effort: effort.into(),
        };
        let reader = std::io::BufReader::new(resp.into_reader());
        use std::io::BufRead;
        let mut parts: Vec<Value> = vec![];
        let failed = |error: String, parts: &[Value]| ResearchFailed {
            error,
            consumption: parts.to_vec(),
        };
        for line in reader.lines() {
            if stop() {
                return Err(failed("stopped".into(), &parts));
            }
            if started.elapsed() > research_max(effort) {
                return Err(failed("the research took too long".into(), &parts));
            }
            let line = match line {
                Ok(l) => l,
                Err(e) => {
                    return Err(failed(format!("the stream broke ({})", e.kind()), &parts));
                }
            };
            let Some(data) = line.strip_prefix("data:") else {
                continue;
            };
            let v: Value = match serde_json::from_str(data.trim()) {
                Ok(v) => v,
                Err(_) => continue,
            };
            let m = if v["message"].is_object() {
                &v["message"]
            } else {
                &v
            };
            match m["type"].as_str().unwrap_or("") {
                "ANSWER" => out.answer.push_str(m["content"].as_str().unwrap_or("")),
                "GROUNDING" => {
                    for r in m["references"].as_array().into_iter().flatten() {
                        let src = &r["source"];
                        let title = ["headline", "title", "name"]
                            .iter()
                            .find_map(|k| src[*k].as_str())
                            .unwrap_or("");
                        let url = ["url", "link"]
                            .iter()
                            .find_map(|k| src[*k].as_str())
                            .and_then(|u| news::safe_link(u, None));
                        let item = json!({"title": news::clean_text(title).chars().take(200).collect::<String>(), "url": url, "tool": r["tool_name"]});
                        if (!title.is_empty() || url.is_some())
                            && !out.sources.contains(&item)
                            && out.sources.len() < 40
                        {
                            out.sources.push(item);
                        }
                    }
                }
                "PLANNING" => {
                    if let Some(step) = m["plan"]["steps"]
                        .as_array()
                        .and_then(|a| a.iter().find(|s| s["status"] == "IN_PROGRESS"))
                    {
                        progress(
                            &news::clean_text(step["description"].as_str().unwrap_or(""))
                                .chars()
                                .take(100)
                                .collect::<String>(),
                        );
                    }
                }
                "ACTION" => progress(&format!(
                    "using {}",
                    news::clean_text(m["tool_name"].as_str().unwrap_or("a tool"))
                )),
                "AUDIT" => parts.extend(audit_consumption(m)),
                "ERROR" => {
                    return Err(failed(
                        format!(
                            "the research agent failed: {}",
                            news::clean_text(m["error"].as_str().unwrap_or(""))
                                .chars()
                                .take(160)
                                .collect::<String>()
                        ),
                        &parts,
                    ));
                }
                "COMPLETE" => {
                    out.consumption = m["consumption"].clone();
                    return Ok(out);
                }
                _ => {}
            }
        }
        if out.answer.is_empty() {
            Err(failed(
                "the research ended without an answer".into(),
                &parts,
            ))
        } else {
            Ok(out)
        }
    }
}

fn credits(u: &Value) -> Option<f64> {
    crate::newsfeed::bigdata_token_credits(u)
}

pub fn research_credits(consumption: &Value) -> (f64, f64) {
    let (mut credits, mut unpriced) = (0.0, 0.0);
    for c in consumption.as_array().into_iter().flatten() {
        let n = |k: &str| c[k].as_f64().unwrap_or(0.0);
        match c["content_tier"].as_str() {
            Some(tier) => credits += n("tokens_count") * crate::newsfeed::bigdata_price(tier),
            None => {
                unpriced +=
                    n("input_tokens") + n("output_tokens") + n("cached_tokens") + n("tokens_count")
            }
        }
    }
    (credits, unpriced)
}

pub fn page_ok(url: &str) -> Result<(), String> {
    let u = url.trim();
    if u.len() > 2000 || u.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err("not an address".into());
    }
    let Some(host) = news::host_of(u) else {
        return Err("only http or https addresses".into());
    };
    let rest = u.split_once("://").map(|x| x.1).unwrap_or("");
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.contains('@') {
        return Err("no address with a user or password in it".into());
    }
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    let numeric = host
        .split('.')
        .all(|l| !l.is_empty() && (l.chars().all(|c| c.is_ascii_digit()) || l.starts_with("0x")));
    if numeric && host.parse::<std::net::Ipv4Addr>().is_err() {
        return Err("not this machine, the home network or the tailnet".into());
    }
    let private = host == "localhost"
        || host.ends_with(".local")
        || host.ends_with(".ts.net")
        || host.ends_with(".internal")
        || !host.contains('.')
        || host.parse::<std::net::Ipv4Addr>().is_ok_and(|ip| {
            ip.is_private()
                || ip.is_loopback()
                || ip.is_link_local()
                || ip.is_unspecified()
                || (ip.octets()[0] == 100 && (64..128).contains(&ip.octets()[1]))
        })
        || host.starts_with('[');
    if private {
        return Err("not this machine, the home network or the tailnet".into());
    }
    Ok(())
}

pub struct Browserbase {
    key: Secret,
    project: Option<String>,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct Page {
    pub url: String,
    pub title: String,
    pub text: String,
    pub links: Vec<(String, String)>,
}

impl Browserbase {
    pub fn from_env(env: &Env) -> Option<Self> {
        Some(Self {
            key: env.secret("BROWSERBASE_API_KEY")?,
            project: env.plain("BROWSERBASE_PROJECT_ID"),
        })
    }

    pub fn test(&self) -> Result<(), String> {
        agent()
            .get(&format!("{BROWSERBASE}/v1/sessions?status=RUNNING"))
            .set("X-BB-API-Key", self.key.expose())
            .call()
            .map(|_| ())
            .map_err(|e| quiet_key(e, &self.key))
    }

    pub fn browse(&self, url: &str) -> Result<(Page, f64), String> {
        page_ok(url)?;
        let started = Instant::now();
        let s: Value = agent()
            .post(&format!("{BROWSERBASE}/v1/sessions"))
            .set("X-BB-API-Key", self.key.expose())
            .send_json(match &self.project {
                Some(p) => json!({"projectId": p, "timeout": 120}),
                None => json!({"timeout": 120}),
            })
            .map_err(|e| noted("browserbase", &self.key, quiet_key(e, &self.key)))?
            .into_json()
            .map_err(|e| format!("not JSON: {}", e.kind()))?;
        let id = s["id"].as_str().unwrap_or("").to_string();
        let connect = s["connectUrl"].as_str().unwrap_or("").to_string();
        if id.is_empty() || connect.is_empty() {
            return Err("Browserbase made no session".into());
        }
        let page = read_page(&connect, url, started + BROWSE_MAX);
        let _ = agent()
            .post(&format!("{BROWSERBASE}/v1/sessions/{id}"))
            .set("X-BB-API-Key", self.key.expose())
            .send_json(json!({"status": "REQUEST_RELEASE"}));
        let secs = started.elapsed().as_secs_f64();
        page.map(|p| (p, secs))
    }
}

fn read_page(connect: &str, url: &str, deadline: Instant) -> Result<Page, String> {
    let (mut ws, _) = tungstenite::connect(connect)
        .map_err(|e| format!("the browser could not be reached ({})", ws_kind(&e)))?;
    match ws.get_mut() {
        tungstenite::stream::MaybeTlsStream::Plain(s) => {
            let _ = s.set_read_timeout(Some(Duration::from_secs(5)));
        }
        tungstenite::stream::MaybeTlsStream::Rustls(t) => {
            let _ = t.get_ref().set_read_timeout(Some(Duration::from_secs(5)));
        }
        _ => {}
    }
    let mut next = 0u64;
    let mut call = |ws: &mut tungstenite::WebSocket<_>,
                    method: &str,
                    params: Value,
                    session: Option<&str>|
     -> Result<Value, String> {
        next += 1;
        let id = next;
        let mut msg = json!({"id": id, "method": method, "params": params});
        if let Some(s) = session {
            msg["sessionId"] = json!(s);
        }
        ws.send(tungstenite::Message::Text(msg.to_string()))
            .map_err(|e| format!("the browser stopped answering ({})", ws_kind(&e)))?;
        loop {
            if Instant::now() > deadline {
                return Err("the page took too long".into());
            }
            match ws.read() {
                Ok(tungstenite::Message::Text(t)) => {
                    let v: Value = serde_json::from_str(&t).unwrap_or(Value::Null);
                    if v["id"].as_u64() == Some(id) {
                        if let Some(e) = v["error"]["message"].as_str() {
                            return Err(format!("the browser said: {}", short(e)));
                        }
                        return Ok(v["result"].clone());
                    }
                }
                Ok(_) => {}
                Err(tungstenite::Error::Io(e))
                    if e.kind() == ErrorKind::WouldBlock || e.kind() == ErrorKind::TimedOut => {}
                Err(e) => {
                    return Err(format!("the browser stopped answering ({})", ws_kind(&e)));
                }
            }
        }
    };
    let targets = call(&mut ws, "Target.getTargets", json!({}), None)?;
    let target = targets["targetInfos"]
        .as_array()
        .and_then(|a| a.iter().find(|t| t["type"] == "page"))
        .and_then(|t| t["targetId"].as_str().map(str::to_string));
    let target = match target {
        Some(t) => t,
        None => call(
            &mut ws,
            "Target.createTarget",
            json!({"url": "about:blank"}),
            None,
        )?["targetId"]
            .as_str()
            .unwrap_or("")
            .to_string(),
    };
    let session = call(
        &mut ws,
        "Target.attachToTarget",
        json!({"targetId": target, "flatten": true}),
        None,
    )?["sessionId"]
        .as_str()
        .unwrap_or("")
        .to_string();
    call(
        &mut ws,
        "Page.navigate",
        json!({"url": url}),
        Some(&session),
    )?;
    loop {
        let r = call(
            &mut ws,
            "Runtime.evaluate",
            json!({"expression": "document.readyState", "returnByValue": true}),
            Some(&session),
        )?;
        if r["result"]["value"] == "complete" {
            break;
        }
        if Instant::now() + Duration::from_secs(5) > deadline {
            break;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    std::thread::sleep(Duration::from_millis(1500));
    let r = call(
        &mut ws,
        "Runtime.evaluate",
        json!({"expression": "JSON.stringify({u: location.href, t: document.title, x: (document.body ? document.body.innerText : '').slice(0, 20000), l: [...document.links].slice(0, 60).map(a => [(a.innerText || '').trim().slice(0, 80), a.href])})", "returnByValue": true}),
        Some(&session),
    )?;
    let _ = ws.close(None);
    let v: Value =
        serde_json::from_str(r["result"]["value"].as_str().unwrap_or("{}")).unwrap_or(Value::Null);
    let text: String = v["x"]
        .as_str()
        .unwrap_or("")
        .chars()
        .filter(|c| !c.is_control() || *c == '\n')
        .take(PAGE_TEXT_MAX)
        .collect();
    let links = v["l"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .filter_map(|l| {
            let href = l[1].as_str()?;
            news::safe_link(href, None).map(|h| (news::clean_text(l[0].as_str().unwrap_or("")), h))
        })
        .collect();
    Ok(Page {
        url: v["u"].as_str().unwrap_or(url).to_string(),
        title: news::clean_text(v["t"].as_str().unwrap_or("")),
        text,
        links,
    })
}

fn short(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).take(120).collect()
}

#[cfg(test)]
mod archive_tests {
    use super::*;

    #[test]
    fn an_archive_search_asks_for_its_words_days_and_nothing_else() {
        let day = |d| chrono::NaiveDate::from_ymd_opt(2026, 12, d);
        let all = ArchiveAsk {
            symbol: " plmf ".into(),
            words: "\"FDA approval\" & café".into(),
            kind: "press_release".into(),
            tone: "negative".into(),
            from: day(1),
            to: day(2),
            cursor: "ab_c=".into(),
        };
        assert_eq!(
            marketnews_archive_query(&all).unwrap(),
            "category=stocks&limit=50&tickers=PLMF&q=%22FDA%20approval%22%20%26%20caf%C3%A9\
             &type=press_release&sentiment=negative\
             &from=2026-12-01T05:00:00Z&to=2026-12-03T04:59:59Z&cursor=ab_c%3D"
        );
        assert_eq!(
            marketnews_archive_query(&ArchiveAsk::default()).unwrap(),
            "category=stocks&limit=50"
        );
        let with = |f: fn(&mut ArchiveAsk)| {
            let mut a = ArchiveAsk::default();
            f(&mut a);
            marketnews_archive_query(&a)
        };
        assert_eq!(
            with(|a| a.symbol = "LEN.B".into()).unwrap(),
            "category=stocks&limit=50&tickers=LEN.B,LEN-B"
        );
        assert_eq!(
            with(|a| a.symbol = "btc/usd".into()).unwrap(),
            "category=crypto&limit=50&tickers=BTC"
        );
        assert!(with(|a| a.symbol = "A&limit=1".into()).is_err());
        assert!(with(|a| a.symbol = "/ES".into()).is_err());
        assert!(with(|a| a.symbol = "A&B/USD".into()).is_err());
        assert!(with(|a| a.words = "x".repeat(201)).is_err());
        assert!(with(|a| a.kind = "news&x=1".into()).is_err());
        assert!(with(|a| a.tone = "happy".into()).is_err());
        assert!(with(|a| a.cursor = "a&b".into()).is_err());
        assert!(
            marketnews_archive_query(&ArchiveAsk {
                from: day(3),
                ..all
            })
            .is_err()
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_connect_and_a_vendor_error_say_no_key() {
        let deadline = Instant::now() + Duration::from_secs(5);
        let e = read_page(
            "ws://127.0.0.1:1/devtools/browser/x?signingKey=sk_sign_abc123SECRET",
            "https://example.com/",
            deadline,
        )
        .unwrap_err();
        assert!(!e.contains("SECRET") && !e.contains("127.0.0.1"), "{e}");
        let key = Env::from_text("K=bb_live_KEY0123456789\n")
            .secret("K")
            .unwrap();
        let t = scrub("HTTP 401 bad key bb_live_KEY0123456789".into(), &key);
        assert_eq!(t, "HTTP 401 bad key [key]");
    }

    #[test]
    fn only_public_web_pages_may_be_opened() {
        assert!(page_ok("https://www.reuters.com/markets/").is_ok());
        for bad in [
            "http://127.0.0.1:8770/ticket",
            "http://localhost:8770",
            "https://terminal.example.ts.net/limits",
            "http://192.168.1.20/",
            "http://100.101.2.3/",
            "https://user:pass@example.com/",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "http://intranet/",
            "http://127.1/",
            "http://0x7f.0.0.1/",
            "http://2130706433/",
            "http://0177.0.0.1/",
            "http://localhost./",
            "https://terminal.example.ts.net./limits",
        ] {
            assert!(page_ok(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_test_build_has_no_bigdata_address() {
        assert!(!bigdata_base(false).contains("bigdata.com"));
        assert!(!bigdata_base(true).contains("bigdata.com"));
        let b = Bigdata {
            key: Env::from_text("K=bd-key-for-the-tests-0001\n")
                .secret("K")
                .unwrap(),
        };
        for e in [
            b.news_search(json!({})).unwrap_err(),
            b.search("gold", 1, 5).unwrap_err(),
            b.test().unwrap_err(),
            b.research("gold", "lite", None, None, None, &|_| {}, &|| false)
                .unwrap_err()
                .error,
        ] {
            assert!(e.starts_with("no connection"), "{e}");
        }
    }

    #[test]
    fn a_test_build_reaches_neither_finnhub_nor_the_sec() {
        for real in [FINNHUB, SEC_FILES, SEC_DATA] {
            assert_eq!(outside_base(real), NOWHERE);
        }
        let key = "fh-key-for-the-tests-0001";
        let f = Finnhub {
            key: Env::from_text(&format!("K={key}\n")).secret("K").unwrap(),
        };
        let d = chrono::NaiveDate::from_ymd_opt(2026, 12, 2).unwrap();
        for e in [
            f.market_news().unwrap_err(),
            f.company_news("AAPL", d, d).unwrap_err(),
            f.company_profile2("AAPL").unwrap_err(),
            f.test().unwrap_err(),
        ] {
            assert!(e.starts_with("no connection") && !e.contains(key), "{e}");
        }
        assert_eq!(
            f.company_news("7203.T", d, d).unwrap_err(),
            "not a symbol Finnhub's free plan covers"
        );
        assert_eq!(
            f.company_profile2("7203.T").unwrap_err(),
            "not a symbol Finnhub's free plan covers"
        );
        let s = Sec::new("someone@example.org").unwrap();
        assert!(s.tickers().unwrap_err().starts_with("no connection"));
        assert!(
            s.tickers_exchange()
                .unwrap_err()
                .starts_with("no connection")
        );
        assert!(
            s.submissions(320193)
                .unwrap_err()
                .starts_with("no connection")
        );
    }

    fn answering(answer: String) -> (String, Arc<std::sync::atomic::AtomicUsize>) {
        use std::io::{Read, Write};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let at = format!("http://{}", l.local_addr().unwrap());
        let n = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let n2 = n.clone();
        l.set_nonblocking(true).unwrap();
        std::thread::spawn(move || {
            let end = Instant::now() + Duration::from_secs(10);
            while Instant::now() < end {
                match l.accept() {
                    Ok((mut s, _)) => {
                        n2.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                        let _ = s.set_read_timeout(Some(Duration::from_secs(2)));
                        let mut b = [0u8; 4096];
                        let _ = s.read(&mut b);
                        let _ = s.write_all(answer.as_bytes());
                    }
                    Err(_) => std::thread::sleep(Duration::from_millis(10)),
                }
            }
        });
        (at, n)
    }

    use std::sync::Arc;

    #[test]
    fn a_press_source_is_never_reached_from_a_test_and_never_followed_off() {
        assert_eq!(outside_base(WIREALPHA), NOWHERE);
        let key = "wa-live-key-for-the-tests-0001";
        let w = WireAlpha {
            key: Env::from_text(&format!("K={key}\n")).secret("K").unwrap(),
        };
        for e in [w.articles(0).unwrap_err(), w.newest_release().unwrap_err()] {
            assert!(e.starts_with("no connection") && !e.contains(key), "{e}");
        }
        let (at, n) = answering(
            "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:9/elsewhere\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".into(),
        );
        let e = get_bytes(agent().get(&format!("{at}/api/v1/articles/")), 100, &[]).unwrap_err();
        assert_eq!(e, "HTTP 302");
        assert_eq!(n.load(std::sync::atomic::Ordering::SeqCst), 1);
        let (at, _) = answering(format!(
            "HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n{{\"data\": [{}]}}",
            "1,".repeat(200)
        ));
        let e = get_bytes(agent().get(&format!("{at}/x")), 100, &[]).unwrap_err();
        assert_eq!(e, TOO_LARGE);
        let (at, _) = answering(
            "HTTP/1.1 401 Unauthorized\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n{\"message\": \"bad key wa-live-key-for-the-test\"}".into(),
        );
        let e = get_bytes(
            agent().get(&format!("{at}/x")),
            100,
            &[("wa-live-key-for-the-test", "[key]")],
        )
        .unwrap_err();
        assert!(e.starts_with("HTTP 401") && !e.contains("wa-live"), "{e}");
    }

    #[test]
    fn alpaca_is_asked_at_its_news_path_only() {
        assert_eq!(ALPACA, "https://data.alpaca.markets");
        assert_eq!(ALPACA_STREAM, "wss://stream.data.alpaca.markets");
        assert_eq!(ALPACA_NEWS, "/v1beta1/news");
        assert_eq!(outside_base(ALPACA), NOWHERE);
        assert_eq!(outside_stream_base(ALPACA_STREAM), STREAM_NOWHERE);
        assert!(Alpaca::address("x").starts_with(&format!("{NOWHERE}/v1beta1/news?")));
        assert_eq!(
            Alpaca::stream_address(),
            format!("{STREAM_NOWHERE}/v1beta1/news")
        );
        let src = include_str!("vendors.rs");
        let client =
            &src[src.find("pub struct Alpaca {").unwrap()..src.find("pub fn email_ok").unwrap()];
        let body = |f: &str| {
            let s = &src[src.find(f).unwrap()..];
            &s[..s.find("\n}\n").unwrap()]
        };
        let ag = body("fn agent() -> ureq::Agent");
        let bigdata = body("pub fn bigdata_base(");
        assert_eq!(bigdata.matches("std::env::current_exe()").count(), 1);
        let bigdata_rest = bigdata.replacen("std::env::current_exe()", "", 1);
        let mut parts = vec![client, ag, bigdata_rest.as_str()];
        for f in [
            "pub fn alpaca_token_ok(",
            "pub fn alpaca_query(",
            "pub fn alpaca_symbols_query(",
            "pub fn outside_base(",
            "pub fn outside_stream_base(",
            "pub fn base_for(",
            "fn get_bytes(",
        ] {
            parts.push(body(f));
        }
        for part in parts {
            let f = alpaca_client_faults(part);
            assert!(f.is_empty(), "{f:?}");
        }
        for planted in [
            "std :: env :: var(\"X\")",
            "std::/*x*/env::var_os(\"X\")",
            "concat!(\"pro\", \"xy\")",
            "[\"base\", \"_url\"].concat()",
            "concat!(\"Set\", \"tings\")",
            "format!(\"{}{}\", \"con\", \"fig\")",
        ] {
            assert!(!alpaca_client_faults(planted).is_empty(), "{planted}");
        }
        assert!(ag.contains(".redirects(0)"));
        let t = chrono::DateTime::parse_from_rfc3339("2026-11-27T15:00:00Z")
            .unwrap()
            .with_timezone(&chrono::Utc);
        assert_eq!(
            alpaca_query(50, t, None).unwrap(),
            "limit=50&sort=desc&include_content=true&start=2026-11-27T15:00:00Z"
        );
        assert_eq!(
            alpaca_symbols_query(50, t, &["FDVS".into(), "BRK.B".into()], None).unwrap(),
            "limit=50&sort=desc&include_content=true&start=2026-11-27T15:00:00Z&symbols=FDVS,BRK.B"
        );
        assert!(alpaca_symbols_query(50, t, &[], None).is_err());
        assert!(alpaca_symbols_query(50, t, &["X&feed=sip".into()], None).is_err());
        assert_eq!(
            alpaca_query(500, t, Some("Ab+c/d==")).unwrap(),
            "limit=50&sort=desc&include_content=true&start=2026-11-27T15:00:00Z&page_token=Ab%2Bc%2Fd%3D%3D"
        );
        for bad in [
            "",
            "a&symbols=X",
            "a?x",
            "a#x",
            "../v2/orders",
            "a b",
            "%2F",
            &"a".repeat(513),
        ] {
            assert!(alpaca_query(50, t, Some(bad)).is_err(), "{bad}");
        }
        assert!(
            Alpaca::address_at(AlpacaPath::Movers, "top=50")
                .starts_with(&format!("{NOWHERE}/v1beta1/screener/stocks/movers?"))
        );
        assert!(
            Alpaca::address_at(AlpacaPath::CryptoQuotes, "symbols=BTC%2FUSD")
                .starts_with(&format!("{NOWHERE}/v1beta3/crypto/us/latest/quotes?"))
        );
        assert_eq!(alpaca_crypto_query("BTC/USD").unwrap(), "symbols=BTC%2FUSD");
        for bad in ["BTCUSD", "BTC/USD&feed=x", "btc/usd", "BTC/EUR", ""] {
            assert!(alpaca_crypto_query(bad).is_err(), "{bad}");
        }
        assert!(
            Alpaca::address_at(AlpacaPath::CryptoSnapshots, "symbols=BTC%2FUSD")
                .starts_with(&format!("{NOWHERE}/v1beta3/crypto/us/snapshots?"))
        );
        assert!(
            Alpaca::address_at(AlpacaPath::CryptoBars, "symbols=BTC%2FUSD")
                .starts_with(&format!("{NOWHERE}/v1beta3/crypto/us/bars?"))
        );
        assert_eq!(
            alpaca_crypto_snapshots_query(&["BTC/USD".into(), "ETH/USD".into()]).unwrap(),
            "symbols=BTC%2FUSD,ETH%2FUSD"
        );
        assert!(alpaca_crypto_snapshots_query(&[]).is_err());
        assert!(alpaca_crypto_snapshots_query(&["BTCUSD".into()]).is_err());
        let end = t + chrono::Duration::hours(24);
        assert_eq!(
            alpaca_crypto_bars_query("BTC/USD", "5Min", t, end, 500, "asc").unwrap(),
            format!(
                "symbols=BTC%2FUSD&timeframe=5Min&start={}&end={}&limit=500&sort=asc",
                t.to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
                end.to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
            )
        );
        assert!(alpaca_crypto_bars_query("BTCUSD", "5Min", t, end, 500, "asc").is_err());
        assert!(alpaca_crypto_bars_query("BTC/USD", "2Min", t, end, 500, "asc").is_err());
        assert!(alpaca_crypto_bars_query("BTC/USD", "5Min", end, t, 500, "asc").is_err());
        assert_eq!(
            alpaca_overnight_query(&["FDVS".into(), "BRK.B".into()]).unwrap(),
            "symbols=FDVS,BRK.B&feed=overnight"
        );
        assert_eq!(
            alpaca_snapshots_query(&["FDVS".into()], "iex").unwrap(),
            "symbols=FDVS&feed=iex"
        );
        assert_eq!(
            alpaca_snapshots_query(&["FDVS".into()], "sip").unwrap(),
            "symbols=FDVS&feed=sip"
        );
        assert_eq!(
            alpaca_bars_query_feed("5Min", t - chrono::Duration::days(20), t, 60, "iex", "desc")
                .unwrap(),
            "timeframe=5Min&start=2026-11-07T15:00:00Z&end=2026-11-27T15:00:00Z&limit=60&adjustment=raw&feed=iex&sort=desc"
        );
        assert_eq!(
            alpaca_bars_query_feed("1Min", t - chrono::Duration::days(2), t, 2000, "sip", "asc")
                .unwrap(),
            "timeframe=1Min&start=2026-11-25T15:00:00Z&end=2026-11-27T15:00:00Z&limit=2000&adjustment=raw&feed=sip&sort=asc"
        );
        assert_eq!(
            alpaca_bars_query_feed("1Day", t - chrono::Duration::days(30), t, 500, "sip", "asc")
                .unwrap(),
            "timeframe=1Day&start=2026-10-28T15:00:00Z&end=2026-11-27T15:00:00Z&limit=500&adjustment=split&feed=sip&sort=asc"
        );
        assert!(alpaca_sip_denied(
            "HTTP 403 subscription does not permit querying recent SIP data"
        ));
        assert!(alpaca_sip_denied(
            "stream code 405: insufficient subscription"
        ));
        assert!(!alpaca_sip_denied("HTTP 429 too many requests"));
        assert!(alpaca_bars_query_feed("2Hour", t, t, 60, "iex", "desc").is_err());
        let before = t - chrono::Duration::days(1);
        assert!(alpaca_bars_query_feed("1Day", t, before, 60, "iex", "desc").is_err());
        for bad in [
            vec![],
            vec!["a".to_string()],
            vec!["X&feed=sip".to_string()],
        ] {
            assert!(alpaca_overnight_query(&bad).is_err());
        }
        let many: Vec<String> = (0..=ALPACA_SNAPSHOT_MAX).map(|i| format!("Z{i}")).collect();
        assert!(alpaca_overnight_query(&many).is_err());
        let (id, secret) = ("PKMADEUPKEYID0001", "made-up-alpaca-secret-0001");
        let a = Alpaca {
            id: Env::from_text(&format!("K={id}\n")).secret("K").unwrap(),
            secret: Env::from_text(&format!("S={secret}\n"))
                .secret("S")
                .unwrap(),
        };
        for e in [
            a.news(t, None).unwrap_err(),
            a.news_for_symbols(t, &["FDVS".into()], None).unwrap_err(),
            a.newest(t).unwrap_err(),
            a.movers().unwrap_err(),
            a.most_actives().unwrap_err(),
            a.overnight_snapshots(&["FDVS".into()]).unwrap_err(),
            a.snapshots_with_feed(&["FDVS".into()], "iex").unwrap_err(),
            a.bars_with_feed(
                "FDVS",
                "1Day",
                t - chrono::Duration::days(20),
                t,
                60,
                "iex",
                "desc",
                None,
            )
            .unwrap_err(),
        ] {
            assert!(
                e.starts_with("no connection") && !e.contains(id) && !e.contains(secret),
                "{e}"
            );
        }
        match a.stream(&[], &Vec::new, &|| true, &mut |_| {}) {
            AlpacaStreamEnd::Closed(e) => {
                assert!(
                    e.starts_with("no connection") && !e.contains(id) && !e.contains(secret),
                    "{e}"
                );
            }
            other => panic!("expected Closed in test build, got {other:?}"),
        }
        assert!(
            a.news(t, Some("a&x"))
                .unwrap_err()
                .contains("not a token's shape")
        );
        let (at, n) = answering(
            "HTTP/1.1 301 Moved\r\nLocation: http://127.0.0.1:9/v2/orders\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".into(),
        );
        let e = get_bytes(agent().get(&format!("{at}/v1beta1/news")), 100, &[]).unwrap_err();
        assert_eq!(e, "HTTP 301");
        assert_eq!(n.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    fn scanned(path: &str, text: String) -> String {
        if path != "crates/web/src/vendors.rs" {
            return text;
        }
        let mut out = text.clone();
        for r in test_module_spans(&text).into_iter().rev() {
            out.replace_range(r, "");
        }
        out
    }

    fn project_texts() -> Vec<(String, String)> {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let mut dirs: Vec<_> = [
            "crates",
            "screen/src",
            "screen/tests",
            "tools",
            "sidecar",
            "config",
            "docs",
        ]
        .iter()
        .map(|d| root.join(d))
        .collect();
        let mut out = vec![];
        while let Some(d) = dirs.pop() {
            let Ok(list) = std::fs::read_dir(&d) else {
                continue;
            };
            for e in list.flatten() {
                let p = e.path();
                let name = e.file_name().to_string_lossy().to_string();
                if name.starts_with('.') {
                    continue;
                }
                if p.is_dir() {
                    if name != "target" && name != "node_modules" {
                        dirs.push(p);
                    }
                    continue;
                }
                let Ok(mut text) = std::fs::read_to_string(&p) else {
                    continue;
                };
                let rel = p
                    .strip_prefix(&root)
                    .unwrap_or(&p)
                    .to_string_lossy()
                    .replace('\\', "/");
                if rel == "crates/web/src/vendors.rs" {
                    let spans = test_module_spans(&text);
                    assert!(!spans.is_empty(), "vendors.rs test module span");
                    text = without_spans(&text, &spans);
                }
                out.push((rel, text));
            }
        }
        out
    }

    fn test_module_spans(text: &str) -> Vec<std::ops::Range<usize>> {
        let b = text.as_bytes();
        let ident = |c: u8| c.is_ascii_alphanumeric() || c == b'_';
        let close = |open: usize| -> Option<usize> {
            let (mut i, mut depth) = (open, 0usize);
            while i < b.len() {
                match b[i] {
                    b'{' => depth += 1,
                    b'}' => {
                        depth -= 1;
                        if depth == 0 {
                            return Some(i + 1);
                        }
                    }
                    b'/' if b.get(i + 1) == Some(&b'/') => {
                        i += b[i..].iter().position(|&c| c == b'\n')?;
                    }
                    b'/' if b.get(i + 1) == Some(&b'*') => {
                        let mut nest = 0usize;
                        loop {
                            match (b.get(i)?, b.get(i + 1)) {
                                (b'/', Some(b'*')) => (nest, i) = (nest + 1, i + 2),
                                (b'*', Some(b'/')) => {
                                    (nest, i) = (nest - 1, i + 2);
                                    if nest == 0 {
                                        break;
                                    }
                                }
                                _ => i += 1,
                            }
                        }
                        continue;
                    }
                    b'r' if i == 0 || !ident(b[i - 1]) => {
                        let hashes = b[i + 1..].iter().take_while(|&&c| c == b'#').count();
                        if b.get(i + 1 + hashes) == Some(&b'"') {
                            let end = ["\"", &"#".repeat(hashes)].concat();
                            let from = i + 2 + hashes;
                            i = from + text[from..].find(&end)? + end.len();
                            continue;
                        }
                    }
                    b'"' => {
                        i += 1;
                        loop {
                            match b.get(i)? {
                                b'\\' => i += 2,
                                b'"' => break,
                                _ => i += 1,
                            }
                        }
                    }
                    b'\'' if b.get(i + 1) == Some(&b'\\') => {
                        i += 3 + b[i + 3..].iter().position(|&c| c == b'\'')?;
                    }
                    b'\'' if b.get(i + 2) == Some(&b'\'') => i += 2,
                    _ => {}
                }
                i += 1;
            }
            None
        };
        let head = "#[cfg(test)]\nmod tests {";
        text.match_indices(head)
            .filter_map(|(at, _)| close(at + head.len() - 1).map(|end| at..end))
            .collect()
    }

    fn without_spans(text: &str, spans: &[std::ops::Range<usize>]) -> String {
        let mut out = text.to_string();
        for r in spans.iter().rev() {
            out.replace_range(r.clone(), "");
        }
        out
    }

    fn char_window(s: &str, mut from: usize, mut to: usize) -> &str {
        to = to.min(s.len());
        from = from.min(to);
        while !s.is_char_boundary(from) {
            from -= 1;
        }
        while !s.is_char_boundary(to) {
            to += 1;
        }
        &s[from..to]
    }

    fn strip_code_comments(text: &str) -> String {
        let b = text.as_bytes();
        let ident = |c: u8| c.is_ascii_alphanumeric() || c == b'_';
        let mut out = String::with_capacity(text.len());
        let mut i = 0;
        while i < b.len() {
            if b[i..].starts_with(b"//") {
                match b[i..].iter().position(|&c| c == b'\n') {
                    Some(nl) => i += nl,
                    None => break,
                }
                continue;
            }
            if b[i..].starts_with(b"/*") {
                let mut nest = 1usize;
                i += 2;
                while i < b.len() && nest > 0 {
                    if b[i..].starts_with(b"/*") {
                        nest += 1;
                        i += 2;
                    } else if b[i..].starts_with(b"*/") {
                        nest -= 1;
                        i += 2;
                    } else {
                        let ch = text[i..].chars().next().unwrap();
                        i += ch.len_utf8();
                    }
                }
                out.push(' ');
                continue;
            }
            if b[i] == b'r' && (i == 0 || !ident(b[i - 1])) {
                let hashes = b[i + 1..].iter().take_while(|&&c| c == b'#').count();
                if b.get(i + 1 + hashes) == Some(&b'"') {
                    let end = ["\"", &"#".repeat(hashes)].concat();
                    let from = i + 2 + hashes;
                    if let Some(off) = text[from..].find(&end) {
                        out.push('"');
                        for ch in text[from..from + off].chars() {
                            if ch == '\\' || ch == '"' {
                                out.push('\\');
                            }
                            out.push(ch);
                        }
                        out.push('"');
                        i = from + off + end.len();
                        continue;
                    }
                }
            }
            if b[i] == b'"' {
                out.push('"');
                i += 1;
                while i < b.len() {
                    let ch = text[i..].chars().next().unwrap();
                    out.push(ch);
                    i += ch.len_utf8();
                    if ch == '\\' && i < b.len() {
                        let esc = text[i..].chars().next().unwrap();
                        out.push(esc);
                        i += esc.len_utf8();
                    } else if ch == '"' {
                        break;
                    }
                }
                continue;
            }
            let ch = text[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
        out
    }

    fn squish_code(text: &str) -> String {
        let mut s = strip_code_comments(text).to_lowercase();
        for g in ["concat!", ".concat()", "format!"] {
            s = s.replace(g, "");
        }
        s.chars()
            .filter(|c| !" \t\r\n\"',[]()+&\\".contains(*c))
            .collect()
    }

    fn alpaca_client_faults(part: &str) -> Vec<&'static str> {
        let low = part.to_lowercase();
        let sq = squish_code(part);
        [
            "env::var", "var_os", "std::env", "proxy", "settings", "config", "base_url",
        ]
        .into_iter()
        .filter(|w| low.contains(w) || sq.contains(w))
        .collect()
    }

    fn join_quoted_parts(text: &str) -> String {
        let mut cur = strip_code_comments(text).to_lowercase();
        loop {
            let b = cur.as_bytes();
            let mut next = String::with_capacity(cur.len());
            let mut i = 0;
            let mut changed = false;
            while i < b.len() {
                let q = b[i];
                if q == b'"' || q == b'\'' {
                    let mut j = i + 1;
                    while j < b.len() {
                        if b[j..].starts_with(b".concat()") {
                            j += 9;
                        } else if b[j..].starts_with(b"concat!") {
                            j += 7;
                        } else if b" \t\r\n,+[]()".contains(&b[j]) {
                            j += 1;
                        } else {
                            break;
                        }
                    }
                    if j > i + 1 && b.get(j) == Some(&q) {
                        i = j + 1;
                        changed = true;
                        continue;
                    }
                }
                let ch = cur[i..].chars().next().unwrap();
                next.push(ch);
                i += ch.len_utf8();
            }
            if !changed {
                return next;
            }
            cur = next;
        }
    }

    fn vendor_aliases(text: &str) -> Vec<String> {
        let clean = strip_code_comments(text);
        let b = clean.as_bytes();
        let ident = |c: u8| c.is_ascii_alphanumeric() || c == b'_';
        let mut tokens = vec![];
        let mut i = 0;
        while i < b.len() {
            if b[i].is_ascii_whitespace() {
                i += 1;
            } else if ident(b[i]) {
                let s = i;
                while i < b.len() && ident(b[i]) {
                    i += 1;
                }
                tokens.push(&clean[s..i]);
            } else if b[i..].starts_with(b"::") {
                tokens.push("::");
                i += 2;
            } else {
                let ch = clean[i..].chars().next().unwrap();
                tokens.push(&clean[i..i + ch.len_utf8()]);
                i += ch.len_utf8();
            }
        }
        let mut out = vec!["vendors".to_string(), "v".to_string()];
        for (j, &tok) in tokens.iter().enumerate() {
            if tok == "vendors"
                && tokens.get(j + 1) == Some(&"as")
                && let Some(&alias) = tokens.get(j + 2)
            {
                out.push(alias.to_string());
            }
            if tok == "vendors"
                && tokens.get(j + 1) == Some(&"::")
                && tokens.get(j + 2) == Some(&"{")
            {
                let mut k = j + 3;
                let mut depth = 1usize;
                while k < tokens.len() && depth > 0 {
                    match tokens[k] {
                        "{" => depth += 1,
                        "}" => depth -= 1,
                        "self" if tokens.get(k + 1) == Some(&"as") => {
                            if let Some(&alias) = tokens.get(k + 2) {
                                out.push(alias.to_string());
                            }
                        }
                        _ => {}
                    }
                    k += 1;
                }
            }
        }
        out
    }

    fn names_alpaca_key_field(text: &str) -> bool {
        let low = text.to_lowercase();
        let sq = squish_code(text);
        let key_id = ["alpaca", "_key_id"].concat();
        let secret_key = ["alpaca", "_secret_key"].concat();
        if [key_id.as_str(), secret_key.as_str()]
            .iter()
            .any(|f| low.contains(f) || sq.contains(f))
        {
            return true;
        }
        for part in ["_key_id", "_secret_key"] {
            for (i, _) in sq.match_indices(part) {
                if char_window(&sq, i.saturating_sub(120), i + part.len() + 120).contains("alpaca")
                {
                    return true;
                }
            }
        }
        false
    }

    /// The one file that may name a broker's own site for "Move at", once and exactly.
    const MOVE_LINKS: &str = "crates/web/src/accounts.rs";

    fn without_move_link(path: &str, text: &str, site: &str) -> String {
        let link = format!("\"https://{site}/\"");
        if path == MOVE_LINKS {
            text.replacen(&link, "\"[move]\"", 1)
        } else {
            text.to_string()
        }
    }

    fn alpaca_address_faults(path: &str, text: &str) -> Vec<String> {
        let site = ["app", "alpaca", "markets"].join(".");
        let moved = without_move_link(path, text, &site);
        let text = moved.as_str();
        let owned;
        let text = if path == "crates/web/src/vendors.rs" {
            owned = without_spans(text, &test_module_spans(text));
            owned.as_str()
        } else {
            text
        };
        let host = ["alpaca", "markets"].join(".");
        let news = ["data", &host].join(".");
        let stream = ["stream", "data", &host].join(".");
        let low = text.to_lowercase();
        let b = low.as_bytes();
        let hosty = |c: u8| c.is_ascii_alphanumeric() || b"-_.%@".contains(&c);
        let longer = |r: &str| {
            let r = r.as_bytes();
            r.first().is_some_and(|&c| {
                c == b'/'
                    || c == b':'
                    || (hosty(c) && c != b'.')
                    || (c == b'.' && r.get(1).is_some_and(|&d| hosty(d)))
            })
        };
        let paper_crate = path.starts_with("crates/alpaca/");
        let stream_place = path == "crates/web/src/vendors.rs"
            || path.starts_with("docs/")
            || path == "crates/news/src/alpaca.rs"
            || path == "screen/src/pages/setupcards.ts";
        let paper = ["paper-api", &host].join(".");
        let live = ["api", &host].join(".");
        let mut faults = vec![];
        for (i, _) in low.match_indices(&host) {
            let mut s = i;
            while s > 0 && hosty(b[s - 1]) {
                s -= 1;
            }
            let after = &low[i + host.len()..];
            let named = &low[s..i + host.len()];
            if paper_crate && (named == paper || named == live) && low[..s].ends_with("https://") {
                if !after.starts_with("/v2/") && longer(after) {
                    faults.push(format!("{path}: a trading path other than /v2/"));
                }
                continue;
            }
            let rest_ok = named == news.as_str()
                && (!low[..s].ends_with("://") || low[..s].ends_with("https://"));
            let stream_ok = stream_place
                && named == stream.as_str()
                && (!low[..s].ends_with("://") || low[..s].ends_with("wss://"));
            if !rest_ok && !stream_ok {
                faults.push(format!("{path}: the host {}", &low[s..i + host.len()]));
            }
            let next = after.bytes().next();
            match next {
                Some(b'/') => {
                    let path_ok = after
                        .strip_prefix("/v1beta1/news")
                        .is_some_and(|r| !longer(r));
                    if !path_ok {
                        faults.push(format!("{path}: a path other than /v1beta1/news"));
                    }
                }
                _ if longer(after) => faults.push(format!("{path}: a port or a longer host")),
                _ => {}
            }
        }
        let non_test = if paper_crate {
            without_spans(text, &test_module_spans(text))
        } else {
            text.to_string()
        };
        let stripped = strip_code_comments(&non_test);
        let joined = join_quoted_parts(&stripped);
        if joined.matches(&host).count() > stripped.to_lowercase().matches(&host).count() {
            faults.push(format!("{path}: a host built from split parts"));
        }
        let mut cleaned = joined.replace(&stream, "[ok]").replace(&news, "[ok]");
        if paper_crate {
            cleaned = cleaned.replace(&format!("https://{paper}"), "[ok]");
            cleaned = cleaned.replace(&format!("https://{live}"), "[ok]");
        }
        if cleaned.contains(&host) || cleaned.contains("alpacamarkets") {
            faults.push(format!("{path}: a host built from parts"));
        }
        for (i, _) in cleaned.match_indices("markets") {
            if char_window(&cleaned, i.saturating_sub(120), i + 7 + 120).contains("alpaca") {
                faults.push(format!("{path}: a host built from parts"));
            }
        }
        let sq = squish_code(&non_test);
        let top = path.split('/').next().unwrap_or("");
        if ["tools", "sidecar", "config"].contains(&top)
            && (low.contains("alpaca") || sq.contains("alpaca"))
        {
            faults.push(format!("{path}: an Alpaca name outside the program"));
        }
        if path.ends_with("Cargo.toml") && (low.contains("proxy") || sq.contains("proxy")) {
            faults.push(format!("{path}: a proxy feature"));
        }
        let word = |name: &str| {
            text.match_indices(name)
                .filter(|(i, _)| {
                    let after = text.as_bytes().get(i + name.len());
                    let before = i.checked_sub(1).map(|j| text.as_bytes()[j]);
                    !after.is_some_and(|&c| c.is_ascii_alphanumeric() || c == b'_')
                        && !before.is_some_and(|c| c.is_ascii_alphanumeric() || c == b'_')
                })
                .map(|(i, _)| i)
                .collect::<Vec<_>>()
        };
        let (base, stream_base, news_path) = (
            ["ALP", "ACA"].concat(),
            ["ALP", "ACA_STREAM"].concat(),
            ["ALP", "ACA_NEWS"].concat(),
        );
        if path == "crates/web/src/vendors.rs" {
            let address = [
                "format!(\"{}{}?{query}\", outside_base(",
                &base,
                "), path.path())",
            ]
            .concat();
            let stream_address = [
                "format!(\"{}{",
                &news_path,
                "}\", outside_stream_base(",
                &stream_base,
                "))",
            ]
            .concat();
            let paths = [
                ["ALP", "ACA_MOVERS"].concat(),
                ["ALP", "ACA_ACTIVES"].concat(),
                ["ALP", "ACA_SNAPSHOTS"].concat(),
                ["ALP", "ACA_BARS"].concat(),
            ];
            if word(&base).len() != 2
                || word(&stream_base).len() != 2
                || word(&news_path).len() != 3
                || paths.iter().any(|p| word(p).len() != 2)
                || !text.contains(&address)
                || !text.contains(&stream_address)
            {
                faults.push(format!("{path}: the host or path used outside its address"));
            }
        } else {
            let ident = |c: char| c.is_ascii_alphanumeric() || c == '_';
            let prefixes = vendor_aliases(text);
            let named = |s: &str| {
                let s = s.trim_start();
                let name: String = s.chars().take_while(|&c| ident(c)).collect();
                s.starts_with('*')
                    || name == base
                    || name == stream_base
                    || name == news_path
                    || [
                        ["ALP", "ACA_MOVERS"].concat(),
                        ["ALP", "ACA_ACTIVES"].concat(),
                        ["ALP", "ACA_SNAPSHOTS"].concat(),
                        ["ALP", "ACA_BARS"].concat(),
                    ]
                    .contains(&name)
            };
            for p in prefixes.iter().filter(|p| !p.is_empty()) {
                let p = format!("{p}::");
                for (i, _) in text.match_indices(&p) {
                    if text[..i].chars().next_back().is_some_and(ident) {
                        continue;
                    }
                    let rest = text[i + p.len()..].trim_start();
                    let hit = match rest.strip_prefix('{') {
                        Some(g) => g[..g.find('}').unwrap_or(g.len())].split(',').any(named),
                        None => named(rest),
                    };
                    if hit {
                        faults.push(format!("{path}: the host or path used outside vendors.rs"));
                    }
                }
            }
        }
        faults
    }

    #[test]
    fn no_alpaca_address_but_the_news_one_is_written_anywhere() {
        let h = ["alpaca", "markets"].join(".");
        let (base, stream_base, news_path) = (
            ["ALP", "ACA"].concat(),
            ["ALP", "ACA_STREAM"].concat(),
            ["ALP", "ACA_NEWS"].concat(),
        );
        let vendors = include_str!("vendors.rs");
        let vendors = &vendors[..vendors.find("#[cfg(test)]\nmod tests").unwrap()];
        let x = "crates/web/src/x.rs";
        let a = "crates/alpaca/src/lib.rs";
        let planted = [
            (x, format!("\"https://api.{h}/v2/orders\"")),
            (x, format!("\"https://paper-api.{h}\"")),
            (x, format!("\"wss://stream.data.{h}/v2/iex\"")),
            (x, format!("\"wss://stream.data.{h}/v2/sip\"")),
            (x, format!("\"wss://stream.data.{h}/v1beta1/news\"")),
            (
                "crates/web/src/vendors.rs",
                format!("{vendors}\nfn s1() -> &'static str {{ \"ws://stream.data.{h}/v1beta1/news\" }}\n"),
            ),
            (
                "crates/web/src/vendors.rs",
                format!("{vendors}\nfn s2() -> &'static str {{ \"https://stream.data.{h}/v1beta1/news\" }}\n"),
            ),
            (
                "crates/web/src/vendors.rs",
                format!("{vendors}\nfn s3() -> &'static str {{ \"wss://stream.data.{h}:443/v1beta1/news\" }}\n"),
            ),
            (
                "crates/web/src/vendors.rs",
                format!("{vendors}\nfn s4() -> &'static str {{ \"wss://stream.data.{h}/v2/iex\" }}\n"),
            ),
            (x, format!("let s = vendors::{stream_base};")),
            (a, format!("\"wss://stream.data.{h}/v1beta1/news\"")),
            (x, format!("\"https://data.{h}:443/v1beta1/news\"")),
            (x, format!("\"https://data.{h}/v2/stocks\"")),
            (x, format!("\"https://data.{h}/v1beta1/newsx\"")),
            (x, format!("\"https://data.{h}/v1beta1/news/x\"")),
            (x, format!("\"https://data.{h}.example.com\"")),
            (x, "[\"api\", \"alpaca\", \"markets\"].join(\".\")".into()),
            (x, "concat!(\"alpaca\", \".\", \"markets\")".into()),
            (x, "concat!(\"alp\", \"aca.markets\")".into()),
            (x, "concat!(\"alp\", /*x*/ \"aca.markets\")".into()),
            (x, "concat!(\"alp\",\n// x\n\"aca.markets\")".into()),
            (
                x,
                "concat!(\"alp\", /* a /* b */ \"x\" */ \"aca.markets\")".into(),
            ),
            (
                x,
                format!("// {h}\nlet u = concat!(\"data.alp\", /*x*/ \"aca.markets\");"),
            ),
            (x, "[r#\"alp\"#, /*x*/ \"aca.markets\"].concat()".into()),
            (x, "concat!(\"alp\", \"aca.mark\", \"ets\")".into()),
            (x, "format!(\"{}.markets\", \"alpaca\")".into()),
            (x, "format!(\"https://{1}.{0}/v2\", \"markets\", \"alpaca\")".into()),
            (x, format!("format!(\"{{}}/v2/orders\", vendors::{base})")),
            (x, format!("let b = v::{news_path};")),
            (x, "let b = v::ALPACA_SNAPSHOTS;".into()),
            (x, "let b = v::ALPACA_BARS;".into()),
            (x, format!("\"https://data.{h}/v1beta1/screener/stocks/movers\"")),
            (x, format!("let b = &v::{base};")),
            (x, format!("format!(\"{{}}\", {{v::{base}}})")),
            (
                x,
                format!("use crate::vendors::{{outside_base, {news_path}}};"),
            ),
            (x, format!("use crate::vendors::{{\n    {base} as H,\n}};")),
            (x, format!("use crate::vendors::{base} as HOST;")),
            (x, "use crate::vendors::*;".into()),
            (x, format!("use crate::vendors as q;\nlet h = q::{base};")),
            (x, format!("use crate::vendors   as   q;\nlet h = q::{base};")),
            (x, format!("use crate::vendors::{{self as q}};\nlet h = q::{base};")),
            (
                x,
                format!("use crate::vendors::{{outside_base, self as q}};\nlet p = q::{news_path};"),
            ),
            (
                "crates/web/src/vendors.rs",
                format!(
                    "{vendors}\nfn o() -> String {{ format!(\"{{{base}}}{{}}\", \"/v2/orders\") }}\n"
                ),
            ),
            (
                "crates/web/src/vendors.rs",
                format!(
                    "{vendors}\n#[cfg(test)]\nmod tests {{}}\nfn after() -> &'static str {{ \"https://api.{h}\" }}\n"
                ),
            ),
            ("tools/x.py", "BASE = 'https://alpaca.example'".into()),
            ("sidecar/x/x.sh", "ALPACA=1".into()),
            ("config/system.yaml", "alpaca: on".into()),
            (
                "crates/web/Cargo.toml",
                "ureq = { version = \"2\", features = [\"json\", \"proxy-from-env\"] }".into(),
            ),
            ("Cargo.toml", "ureq = { features = [\"proxy\"] }".into()),
            (x, format!("\"https://paper-api.{h}/v2/orders\"")),
            (
                "crates/alpacax/src/lib.rs",
                format!("\"https://paper-api.{h}\""),
            ),
            (x, format!("\"https://api.{h}/v2/\"")),
            (
                "crates/alpacax/src/lib.rs",
                format!("\"https://api.{h}\""),
            ),
            (a, format!("\"http://api.{h}/v2/orders\"")),
            (a, format!("\"wss://api.{h}/v2/\"")),
            (a, format!("\"https://api.{h}/v1/orders\"")),
            (a, format!("\"https://api.{h}:443/v2/\"")),
            (a, format!("\"https://x.api.{h}/v2/\"")),
            (a, format!("\"https://api.{h}.example.com/v2/\"")),
            (a, format!("\"https://data.{h}/v2/stocks\"")),
            (a, format!("\"https://stream.{h}/v2/\"")),
            (
                a,
                format!("#[cfg(test)]\nmod tests {{}}\nconst L: &str = \"https://api.{h}/v2/\"; fn f() -> String {{ [\"https://\", \"api.\", \"alpaca\", \".markets\"].concat() }}"),
            ),
            (a, format!("\"http://paper-api.{h}/v2/orders\"")),
            (a, format!("\"wss://paper-api.{h}/v2/\"")),
            (a, format!("\"https://paper-api.{h}/v1/orders\"")),
            (a, format!("\"https://paper-api.{h}:443/v2/\"")),
            (a, format!("\"https://x.paper-api.{h}/v2/\"")),
            (a, format!("\"https://paper-api.{h}.example.com/v2/\"")),
            (a, "[\"api\", \"alpaca\", \"markets\"].join(\".\")".into()),
            (
                a,
                "#[cfg(test)]\nmod t { [\"api.\", \"alpaca\", \".markets\"] }".into(),
            ),
            (
                a,
                "#[cfg(test)]\nmod tests {}\nfn live() -> String { [\"https://\", \"api.\", \"alpaca\", \".markets\"].concat() }".into(),
            ),
            (
                a,
                "#[cfg(test)]\nmod tests { const O: &str = \"{\"; const C: char = '{'; /* { */ }\nfn live() -> String { [\"https://\", \"api.\", \"alpaca\", \".markets\"].concat() }".into(),
            ),
            (
                a,
                "#[cfg(test)]\nmod tests { [\"api.\", \"alpaca\", \".markets\"]".into(),
            ),
        ];
        for (path, text) in &planted {
            let f = alpaca_address_faults(path, text);
            assert!(!f.is_empty(), "{path}: {text}");
        }
        let one = format!("const ALPACA_SITE: &str = \"https://app.{h}/\";\n");
        assert_eq!(
            alpaca_address_faults(MOVE_LINKS, &one),
            Vec::<String>::new()
        );
        for (path, text) in [
            (x, one.clone()),
            (MOVE_LINKS, one.repeat(2)),
            (MOVE_LINKS, format!("\"https://app.{h}/banking\"")),
            (MOVE_LINKS, format!("\"http://app.{h}/\"")),
            (MOVE_LINKS, format!("\"https://x.app.{h}/\"")),
            (MOVE_LINKS, format!("\"https://app.{h}.example.com/\"")),
            (MOVE_LINKS, format!("\"https://app.{h}/?account=1\"")),
        ] {
            assert!(
                !alpaca_address_faults(path, &text).is_empty(),
                "{path}: {text}"
            );
        }
        let paper_ok = [
            format!("const BASE: &str = \"https://paper-api.{h}\";\n"),
            format!("let u = \"https://paper-api.{h}/v2/orders\";\n"),
            "#[cfg(test)]\nmod tests { [\"https://\", \"api.\", \"alpaca\", \".markets\"] }".into(),
            format!("const LIVE: &str = \"https://api.{h}\";\n"),
            format!("let u = \"https://api.{h}/v2/orders\";\n"),
        ]
        .concat();
        assert_eq!(alpaca_address_faults(a, &paper_ok), Vec::<String>::new());
        let mut seen = 0;
        let mut files = project_texts();
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        files.push((
            "Cargo.toml".into(),
            std::fs::read_to_string(root.join("Cargo.toml")).unwrap(),
        ));
        for (path, text) in &files {
            seen += text.to_lowercase().matches(&h).count();
            let f = alpaca_address_faults(path, text);
            assert!(f.is_empty(), "{f:?}");
        }
        assert!(seen >= 3, "{seen}");
        assert!(files.iter().any(|f| f.0 == "crates/web/src/vendors.rs"));
        assert!(files.iter().any(|f| f.0 == "crates/web/Cargo.toml"));
        assert!(files.iter().any(|f| f.0.starts_with("tools/")));
    }

    /// The text within 80 bytes either side of `at..at + len`, widened to whole characters.
    fn around(low: &str, at: usize, len: usize) -> &str {
        let mut s = at.saturating_sub(80).min(low.len());
        while !low.is_char_boundary(s) {
            s -= 1;
        }
        let mut e = (at + len + 80).min(low.len());
        while !low.is_char_boundary(e) {
            e += 1;
        }
        &low[s..e]
    }

    #[test]
    fn the_slice_around_a_match_keeps_whole_characters() {
        let text = format!("{}\"moomoo\"{}", "·".repeat(50), "—".repeat(50));
        let at = text.find("\"moomoo\"").unwrap();
        for shift in 0..4 {
            let near = around(&text, at + shift, 8);
            assert!(near.contains("moomoo") || shift > 0, "{near}");
        }
        assert_eq!(around("ab", 5, 1), "ab");
    }

    fn official_vector_spans(text: &str) -> Vec<std::ops::Range<usize>> {
        let tests = test_module_spans(text);
        let mut out = vec![];
        for (head, tail) in [
            ("const VECTOR_QUERY", "];"),
            ("fn vector_host() -> String {", "\n    }"),
        ] {
            for (at, _) in text.match_indices(head) {
                if let Some(n) = text[at..].find(tail)
                    && tests.iter().any(|t| t.contains(&at))
                {
                    out.push(at..at + n + tail.len());
                }
            }
        }
        out
    }

    fn webull_address_faults(path: &str, text: &str) -> Vec<String> {
        let moved = without_move_link(path, text, &["app", "webull", "com"].join("."));
        let text = moved.as_str();
        let low = text.to_lowercase();
        let b = low.as_bytes();
        let hosty = |c: u8| c.is_ascii_alphanumeric() || b"-_.%@:".contains(&c);
        let sandbox = ["api.sandbox", "webull", "com"].join(".");
        let production = ["api", "webull", "com"].join(".");
        let ours = path.starts_with("crates/webull/");
        let mut faults = vec![];
        for d in [
            ["webull", "com"].join("."),
            ["webullsolutions", "com"].join("."),
        ] {
            for (i, _) in low.match_indices(&d) {
                let mut s = i;
                while s > 0 && hosty(b[s - 1]) {
                    s -= 1;
                }
                let end = i + d.len();
                let whole = &low[s..end];
                let after_ok = b.get(end).is_none_or(|c| !hosty(*c));
                let api_host = whole == sandbox || whole == production;
                if !(ours && api_host && low[..s].ends_with("https://") && after_ok) {
                    faults.push(format!("{path}: a Webull address that is not one of the two API hosts in crates/webull: {whole}"));
                }
            }
        }
        let vector = if path == "crates/webull/src/sign.rs" {
            official_vector_spans(text)
        } else {
            vec![]
        };
        let code = path.ends_with(".rs");
        let vendor_files = [
            "crates/station/src/vendor_key.rs",
            "crates/web/examples/sandbox.rs",
            "crates/web/src/lib.rs",
            "crates/web/src/logins.rs",
            "crates/web/src/vendors.rs",
            "crates/web/src/webull_market.rs",
            "crates/web/tests/webull_live.rs",
        ];
        for pat in ["\"webull\"", ".webull\"", "\"webull."] {
            for (i, _) in text.match_indices(pat).filter(|_| code) {
                if vector.iter().any(|r| r.contains(&i)) {
                    continue;
                }
                if pat == "\"webull\"" && vendor_files.contains(&path) {
                    let near = around(&low, i, pat.len());
                    if !near.contains("\"com\"") && !near.contains(".com\"") {
                        continue;
                    }
                }
                faults.push(format!("{path}: a Webull host built from parts"));
            }
        }
        let outside = ["tools/", "sidecar/", "config/"];
        let named = if path == "tools/remote-build.sh" {
            low.replace("data/webull_live", "")
        } else {
            low.clone()
        };
        if outside.iter().any(|o| path.starts_with(o)) && named.contains("webull") {
            faults.push(format!("{path}: Webull named outside the program"));
        }
        faults
    }

    #[test]
    fn no_webull_address_but_the_two_api_hosts_is_written_anywhere() {
        let h = ["webull", "com"].join(".");
        let w = "crates/webull/src/x.rs";
        let x = "crates/web/src/x.rs";
        let planted = [
            (x, format!("\"https://api.{h}/trading/orders/place\"")),
            (x, format!("\"https://api.{h}\"")),
            ("crates/web/src/webull_market.rs", format!("\"https://api.{h}\"")),
            (w, format!("\"https://events-api.{h}\"")),
            (w, format!("\"https://data-api.sandbox.{h}\"")),
            (w, format!("\"https://api.{h}.example.com\"")),
            (w, format!("\"https://api.{h}:443\"")),
            (w, format!("\"http://api.{h}\"")),
            (w, format!("\"https://x.api.{h}\"")),
            (x, format!("\"https://api.sandbox.{h}\"")),
            (w, format!("\"https://events-api.sandbox.{h}\"")),
            (w, format!("\"https://data-api.{h}\"")),
            (w, format!("\"https://quotes.sandbox.{h}\"")),
            (w, format!("\"https://quotes-stream.sandbox.{h}\"")),
            (w, "\"https://global.webullsolutions.com\"".into()),
            (w, format!("\"https://api.sandbox.{h}.example.com\"")),
            (w, format!("\"https://api.sandbox.{h}:443\"")),
            (w, format!("\"http://api.sandbox.{h}\"")),
            (w, format!("\"https://x.api.sandbox.{h}\"")),
            (x, "[\"api\", \"webull\", \"com\"].join(\".\")".into()),
            (
                "crates/web/src/lib.rs",
                "[\"api\", \"webull\", \"com\"].join(\".\")".into(),
            ),
            (x, "concat!(\"api.sandbox.webull\", \".com\")".into()),
            (
                "crates/webull/src/lib.rs",
                "#[cfg(test)]\nmod tests {\n    fn v() { [\"api.\", \"webull\", \".com\"].concat(); }\n}".into(),
            ),
            (
                "crates/webull/src/sign.rs",
                "fn vector_host() -> String {\n        [\"api.\", \"webull\", \".com\"].concat()\n    }".into(),
            ),
            (
                "crates/webull/src/sign.rs",
                "#[cfg(test)]\nmod tests {\n    fn vector_host() -> String {\n        [\"api.\", \"webull\", \".com\"].concat()\n    }\n    fn other() { [\"api.\", \"webull\", \".com\"].concat(); }\n}".into(),
            ),
            ("tools/x.py", "BROKER = 'Webull'".into()),
            ("tools/remote-build.sh", "curl https://webull.example".into()),
            ("tools/x.sh", "'/data/webull_live/'".into()),
            ("config/system.yaml", "webull: on".into()),
        ];
        for (path, text) in &planted {
            assert!(
                !webull_address_faults(path, text).is_empty(),
                "{path}: {text}"
            );
        }
        let one = format!("const WEBULL_SITE: &str = \"https://app.{h}/\";\n");
        assert!(webull_address_faults(MOVE_LINKS, &one).is_empty());
        for (path, text) in [
            (x, one.clone()),
            (MOVE_LINKS, one.repeat(2)),
            (MOVE_LINKS, format!("\"https://app.{h}/transfer\"")),
            (MOVE_LINKS, format!("\"http://app.{h}/\"")),
            (MOVE_LINKS, format!("\"https://x.app.{h}/\"")),
            (MOVE_LINKS, format!("\"https://app.{h}.example.com/\"")),
            (MOVE_LINKS, format!("\"https://app.{h}/?account=1\"")),
        ] {
            assert!(
                !webull_address_faults(path, &text).is_empty(),
                "{path}: {text}"
            );
        }
        assert!(
            webull_address_faults("tools/remote-build.sh", "  '/data/webull_live/'\n").is_empty()
        );
        let good = format!("const BASE: &str = \"https://api.sandbox.{h}\";");
        assert!(webull_address_faults("crates/webull/src/lib.rs", &good).is_empty());
        let live = format!(
            "const LIVE_BASE: &str = \"https://api.{h}\";\nlet u = \"https://api.{h}/trading/orders/place\";"
        );
        assert!(webull_address_faults("crates/webull/src/lib.rs", &live).is_empty());
        let vector = "#[cfg(test)]\nmod tests {\n    const VECTOR_QUERY: [(&str, &str); 1] = [\n        (\"a1\", \"webull\"),\n    ];\n    fn vector_host() -> String {\n        [\"api.\", \"webull\", \".com\"].concat()\n    }\n}";
        assert!(webull_address_faults("crates/webull/src/sign.rs", vector).is_empty());
        let vendors = "crates/web/src/vendors.rs";
        for text in [
            format!("#[cfg(test)]\nmod tests {{}}\nfn live() -> &'static str {{ \"https://api.{h}\" }}"),
            format!("#[cfg(test)]\nmod tests {{ const O: &str = \"{{\"; const C: char = '{{'; /* {{ */ }}\nfn live() -> &'static str {{ \"https://api.{h}\" }}"),
            format!("#[cfg(test)]\nmod tests {{\nfn live() -> &'static str {{ \"https://api.{h}\" }}"),
            "#[cfg(test)]\nmod tests {}\nfn live() -> String { [\"api.\", \"webull\", \".com\"].concat() }".to_string(),
        ] {
            let seen = scanned(vendors, text);
            assert!(!webull_address_faults(vendors, &seen).is_empty(), "{seen}");
        }
        let inside = format!(
            "#[cfg(test)]\nmod tests {{\n    fn t() {{ \"https://api.sandbox.{h}\"; }}\n}}\n"
        );
        assert!(webull_address_faults(vendors, &scanned(vendors, inside)).is_empty());
        let mut files = project_texts();
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        files.push((
            "Cargo.toml".into(),
            std::fs::read_to_string(root.join("Cargo.toml")).unwrap(),
        ));
        let mut seen = 0;
        for (path, text) in &files {
            seen += text.to_lowercase().matches(&h).count();
            let f = webull_address_faults(path, text);
            assert!(f.is_empty(), "{f:?}");
        }
        assert!(seen >= 1, "{seen}");
        assert!(files.iter().any(|f| f.0 == "crates/webull/src/lib.rs"));
    }

    /// Moomoo's addresses: its data hosts in crates/moomoo, its trading Web API host in
    /// crates/moomoo_trade, the one Move link in accounts.rs, a host named in the docs' words
    /// (never a link), and nowhere else.
    fn moomoo_address_faults(path: &str, text: &str) -> Vec<String> {
        let d = ["moomoo", "com"].join(".");
        let moved = without_move_link(path, text, &format!("www.{d}"));
        let text = moved.as_str();
        let low = text.to_lowercase();
        let b = low.as_bytes();
        let hosty = |c: u8| c.is_ascii_alphanumeric() || b"-_.%@:".contains(&c);
        let data_crate = path.starts_with("crates/moomoo/");
        let trade_crate = path.starts_with("crates/moomoo_trade/");
        let web_api = format!("webapi.{d}");
        let data_hosts = [
            (web_api.clone(), "https://"),
            (format!("webapi-quote.{d}"), "wss://"),
            (format!("ai-news-search.{d}"), "https://"),
        ];
        let mut faults = vec![];
        for (i, _) in low.match_indices(&d) {
            let mut s = i;
            while s > 0 && hosty(b[s - 1]) {
                s -= 1;
            }
            let end = i + d.len();
            let whole = &low[s..end];
            let before = &low[..s];
            let next = b.get(end).copied();
            let ok = if data_crate {
                next.is_none_or(|c| !hosty(c))
                    && data_hosts.iter().any(|(h, scheme)| {
                        whole == h.as_str()
                            && (!before.ends_with("://") || before.ends_with(*scheme))
                    })
            } else if trade_crate {
                next.is_none_or(|c| !hosty(c) && c != b'/')
                    && whole == web_api
                    && before.ends_with("https://")
            } else {
                path.starts_with("docs/") && !before.ends_with("://")
            };
            if !ok {
                faults.push(format!(
                    "{path}: a Moomoo address outside its place: {whole}"
                ));
            }
        }
        if path.ends_with(".rs") && !data_crate && !trade_crate {
            for pat in ["\"moomoo\"", ".moomoo\"", "\"moomoo.", "\".moomoo"] {
                for (i, _) in low.match_indices(pat) {
                    let near = around(&low, i, pat.len());
                    if near.contains("\"com\"") || near.contains(".com\"") {
                        faults.push(format!("{path}: a Moomoo host built from parts"));
                    }
                }
            }
        }
        faults
    }

    #[test]
    fn no_moomoo_address_but_its_own_crates_hosts_and_the_move_link_is_written_anywhere() {
        let h = ["moomoo", "com"].join(".");
        let x = "crates/web/src/x.rs";
        let data = "crates/moomoo/src/lib.rs";
        let trade = "crates/moomoo_trade/src/lib.rs";
        let planted = [
            (x, format!("\"https://webapi.{h}\"")),
            (x, format!("\"https://www.{h}/\"")),
            ("crates/station/src/x.rs", format!("\"https://webapi.{h}\"")),
            ("screen/src/x.ts", format!("'https://www.{h}/'")),
            (
                "docs/terminal.md",
                format!("https://webapi.{h}/api/v1.0/accounts"),
            ),
            (x, "[\"moomoo\", \".com\"].concat()".into()),
            (x, "[\"webapi.moomoo\", \"com\"].join(\".\")".into()),
            (
                trade,
                format!("\"https://webapi.{h}/api/v1.0/accounts/1/orders\""),
            ),
            (trade, format!("\"http://webapi.{h}\"")),
            (trade, format!("\"https://webapi-quote.{h}\"")),
            (trade, format!("\"https://webapi.{h}:443\"")),
            (trade, format!("\"https://www.{h}\"")),
            (data, format!("\"https://open.{h}\"")),
            (data, format!("\"https://webapi.{h}.example.com\"")),
            (data, format!("\"ws://webapi-quote.{h}/ws\"")),
            (data, format!("\"https://webapi.{h}:8443\"")),
        ];
        for (path, text) in &planted {
            assert!(
                !moomoo_address_faults(path, text).is_empty(),
                "{path}: {text}"
            );
        }
        let one = format!("pub const MOOMOO_SITE: &str = \"https://www.{h}/\";\n");
        assert!(moomoo_address_faults(MOVE_LINKS, &one).is_empty());
        for text in [
            one.repeat(2),
            format!("\"https://www.{h}/transfer\""),
            format!("\"http://www.{h}/\""),
            format!("\"https://webapi.{h}/\""),
        ] {
            assert!(
                !moomoo_address_faults(MOVE_LINKS, &text).is_empty(),
                "{text}"
            );
        }
        for (path, text) in [
            (trade, format!("\"https://webapi.{h}\"")),
            (data, format!("\"https://webapi.{h}\"")),
            (data, format!("\"wss://webapi-quote.{h}/ws\"")),
            (data, format!("\"https://ai-news-search.{h}\"")),
            (
                "crates/moomoo/tests/wall.rs",
                format!("\"ai-news-search.{h}\","),
            ),
            (
                "docs/notes.md",
                format!("Read from open.{h}'s Web API reference"),
            ),
            (x, "\"source\": \"moomoo\",".into()),
        ] {
            let f = moomoo_address_faults(path, &text);
            assert!(f.is_empty(), "{path}: {text}: {f:?}");
        }
        let mut seen = 0;
        for (path, text) in &project_texts() {
            seen += text.to_lowercase().matches(&h).count();
            let f = moomoo_address_faults(path, text);
            assert!(f.is_empty(), "{f:?}");
        }
        assert!(seen >= 5, "{seen}");
    }

    fn ninjatrader_address_faults(path: &str, text: &str) -> Vec<String> {
        let low = text.to_lowercase();
        let b = low.as_bytes();
        let hosty = |c: u8| c.is_ascii_alphanumeric() || b"-_.%@:".contains(&c);
        let demo = ["demo", "tradovateapi", "com"].join(".");
        let ours = path.starts_with("crates/ninjatrader/");
        let mut faults = vec![];
        let d = ["tradovateapi", "com"].join(".");
        for (i, _) in low.match_indices(&d) {
            let mut s = i;
            while s > 0 && hosty(b[s - 1]) {
                s -= 1;
            }
            let end = i + d.len();
            let whole = &low[s..end];
            let after_ok = b.get(end).is_none_or(|c| !hosty(*c));
            if !(ours && whole == demo && low[..s].ends_with("https://") && after_ok) {
                faults.push(format!(
                    "{path}: a NinjaTrader/Tradovate address that is not the demo REST host in crates/ninjatrader: {whole}"
                ));
            }
        }
        let code = path.ends_with(".rs");
        for pat in ["\"tradovateapi\"", ".tradovateapi\"", "\"tradovateapi."] {
            if code && text.contains(pat) {
                faults.push(format!(
                    "{path}: a NinjaTrader/Tradovate host built from parts"
                ));
            }
        }
        let outside = ["tools/", "sidecar/", "config/"];
        if outside.iter().any(|o| path.starts_with(o))
            && (low.contains("ninjatrader") || low.contains("tradovate"))
        {
            faults.push(format!(
                "{path}: NinjaTrader/Tradovate named outside the program"
            ));
        }
        faults
    }

    #[test]
    fn no_ninjatrader_address_but_the_demo_trading_host_is_written_anywhere() {
        let h = ["tradovateapi", "com"].join(".");
        let n = "crates/ninjatrader/src/x.rs";
        let x = "crates/web/src/x.rs";
        let planted = [
            (n, format!("\"https://live.{h}/v1/order/placeorder\"")),
            (x, format!("\"https://live.{h}/v1\"")),
            (x, format!("\"https://demo.{h}/v1\"")),
            (n, format!("\"https://md.{h}/v1\"")),
            (n, format!("\"https://md-demo.{h}/v1\"")),
            (n, format!("\"wss://demo.{h}/v1/websocket\"")),
            (n, format!("\"wss://md-demo.{h}/v1/websocket\"")),
            (n, format!("\"https://demo.{h}.example.com/v1\"")),
            (n, format!("\"https://demo.{h}:443/v1\"")),
            (n, format!("\"http://demo.{h}/v1\"")),
            (n, format!("\"https://x.demo.{h}/v1\"")),
            (
                x,
                "[\"live\", \"tradovateapi\", \"com\"].join(\".\")".into(),
            ),
            (n, "concat!(\"live.tradovateapi\", \".com\")".into()),
            ("tools/x.py", "BROKER = 'NinjaTrader'".into()),
            ("config/system.yaml", "tradovate: on".into()),
        ];
        for (path, text) in &planted {
            assert!(
                !ninjatrader_address_faults(path, text).is_empty(),
                "{path}: {text}"
            );
        }
        let good = format!("const BASE: &str = \"https://demo.{h}/v1\";");
        assert!(ninjatrader_address_faults("crates/ninjatrader/src/lib.rs", &good).is_empty());

        let mut files = project_texts();
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        files.push((
            "Cargo.toml".into(),
            std::fs::read_to_string(root.join("Cargo.toml")).unwrap(),
        ));
        let mut seen = 0;
        for (path, text) in &files {
            seen += text.to_lowercase().matches(&h).count();
            let f = ninjatrader_address_faults(path, text);
            assert!(f.is_empty(), "{f:?}");
        }
        assert!(seen >= 1, "{seen}");
        assert!(files.iter().any(|f| f.0 == "crates/ninjatrader/src/lib.rs"));
    }

    #[test]
    fn the_live_alpaca_pair_is_never_the_paper_pair() {
        let paper = Env::from_text(
            "ALPACA_KEY_ID=PKPAPERID0000001\nALPACA_SECRET_KEY=paper-secret-0000001\n",
        );
        let live = Env::from_text(
            "ALPACA_LIVE_KEY_ID=AKLIVEID00000001\nALPACA_LIVE_SECRET_KEY=live-secret-00000001\n",
        );
        assert!(AlpacaLive::from_env(&paper).is_none());
        assert!(Alpaca::from_env(&live).is_none());
        assert!(Alpaca::from_env(&paper).is_some());
        assert!(AlpacaLive::from_env(&live).unwrap().trading_keys().is_ok());
        let half = Env::from_text("ALPACA_LIVE_KEY_ID=AKLIVEID00000001\n");
        assert!(AlpacaLive::from_env(&half).is_none());
        let both = Env::from_text(
            "ALPACA_KEY_ID=PKPAPERID0000001\nALPACA_SECRET_KEY=paper-secret-0000001\nALPACA_LIVE_KEY_ID=AKLIVEID00000001\n",
        );
        assert!(AlpacaLive::from_env(&both).is_none());
        let names = |v: &str| {
            crate::vendor_fields(v, "AKLIVEID00000001", Some("live-secret-00000001"))
                .unwrap()
                .iter()
                .map(|f| f.0)
                .collect::<Vec<_>>()
        };
        let live_names = names("alpaca-live");
        assert_eq!(live_names, ["ALPACA_LIVE_KEY_ID", "ALPACA_LIVE_SECRET_KEY"]);
        let paper_names = names("alpaca");
        assert!(live_names.iter().all(|n| !paper_names.contains(n)));
        assert!(crate::vendor_fields("alpaca-live", "AKLIVEID00000001", None).is_err());
        assert!(
            crate::vendor_fields("alpaca-live", "AKLIVEID00000001", Some("AKLIVEID00000001"))
                .is_err()
        );
    }

    #[test]
    fn only_these_files_name_alpacas_key_fields() {
        for planted in [
            "[\"ALPACA\", \"_KEY_ID\"].concat()",
            "concat!(\"ALP\", \"ACA_SECRET\", \"_KEY\")",
            "format!(\"ALPACA{}={}\", \"_KEY_ID\", \"x\")",
            "format!(\"{1}{0}\", \"_SECRET_KEY\", \"ALPACA\")",
        ] {
            assert!(names_alpaca_key_field(planted), "{planted}");
        }
        assert!(!names_alpaca_key_field(
            "const W: &str = \"the Alpaca Key ID and Secret\";"
        ));
        let mut naming: Vec<String> = project_texts()
            .into_iter()
            .filter(|(_, t)| names_alpaca_key_field(t))
            .map(|(p, _)| p)
            .collect();
        naming.sort();
        let writer = ["crates/core/src/env", "file.rs"].concat();
        assert_eq!(
            naming,
            [
                writer.as_str(),
                "crates/station/src/vendor_key.rs",
                // Made-up keys for the practice app only.
                "crates/web/examples/sandbox.rs",
                "crates/web/src/lib.rs",
                "crates/web/src/logins.rs",
                "crates/web/src/vendors.rs",
                "crates/web/tests/alpaca.rs",
                "crates/web/tests/api.rs",
                "docs/terminal.md",
            ]
        );
    }

    #[test]
    fn the_live_webull_pair_is_never_the_sandbox_pair() {
        let paper = Env::from_text(
            "WEBULL_APP_KEY=SANDBOXKEY000001\nWEBULL_APP_SECRET=sandbox-secret-0001\n",
        );
        let live = Env::from_text(
            "WEBULL_LIVE_APP_KEY=LIVEAPPKEY000001\nWEBULL_LIVE_APP_SECRET=live-secret-00000001\n",
        );
        assert!(WebullLive::from_env(&paper).is_none());
        assert!(Webull::from_env(&live).is_none());
        assert_eq!(
            WebullLive::from_env(&live)
                .unwrap()
                .trading_keys()
                .unwrap()
                .mode(),
            webull::Mode::Live
        );
        assert_eq!(
            Webull::from_env(&paper)
                .unwrap()
                .trading_keys()
                .unwrap()
                .mode(),
            webull::Mode::Paper
        );
        let half = Env::from_text("WEBULL_LIVE_APP_KEY=LIVEAPPKEY000001\n");
        assert!(WebullLive::from_env(&half).is_none());
        let names = |v: &str| {
            crate::vendor_fields(v, "LIVEAPPKEY000001", Some("live-secret-00000001"))
                .unwrap()
                .iter()
                .map(|f| f.0)
                .collect::<Vec<_>>()
        };
        let live_names = names("webull-live");
        assert_eq!(
            live_names,
            ["WEBULL_LIVE_APP_KEY", "WEBULL_LIVE_APP_SECRET"]
        );
        assert!(live_names.iter().all(|n| !names("webull").contains(n)));
        assert!(crate::vendor_fields("webull-live", "LIVEAPPKEY000001", None).is_err());
        assert!(
            crate::vendor_fields("webull-live", "LIVEAPPKEY000001", Some("LIVEAPPKEY000001"))
                .is_err()
        );
        let k = WebullLive::from_env(&live).unwrap().trading_keys().unwrap();
        assert!(!format!("{k:?}").contains("LIVEAPPKEY"));
    }

    #[test]
    fn only_these_files_name_webulls_live_key_fields() {
        let fields = [
            ["WEBULL", "_LIVE_APP_KEY"].concat(),
            ["WEBULL", "_LIVE_APP_SECRET"].concat(),
        ];
        let mut naming: Vec<String> = project_texts()
            .into_iter()
            .filter(|(_, t)| fields.iter().any(|f| t.contains(f.as_str())))
            .map(|(p, _)| p)
            .collect();
        naming.sort();
        let writer = ["crates/core/src/env", "file.rs"].concat();
        assert_eq!(
            naming,
            [
                writer.as_str(),
                "crates/station/src/vendor_key.rs",
                // Made-up keys for the practice app only.
                "crates/web/examples/sandbox.rs",
                "crates/web/src/lib.rs",
                "crates/web/src/vendors.rs",
                "docs/terminal.md",
            ]
        );
    }

    #[test]
    fn only_these_files_name_webulls_key_fields() {
        let fields = [
            ["WEBULL", "_APP_KEY"].concat(),
            ["WEBULL", "_APP_SECRET"].concat(),
        ];
        let mut naming: Vec<String> = project_texts()
            .into_iter()
            .filter(|(_, t)| fields.iter().any(|f| t.contains(f.as_str())))
            .map(|(p, _)| p)
            .collect();
        naming.sort();
        let writer = ["crates/core/src/env", "file.rs"].concat();
        assert_eq!(
            naming,
            [
                writer.as_str(),
                "crates/station/src/vendor_key.rs",
                // Made-up keys for the practice app only.
                "crates/web/examples/sandbox.rs",
                "crates/web/src/lib.rs",
                "crates/web/src/logins.rs",
                "crates/web/src/vendors.rs",
                "docs/terminal.md",
            ]
        );
    }

    #[test]
    fn the_sec_email_is_taken_out_of_every_error() {
        let e = "reader@example.org";
        let hid = &[(e, EMAIL_MARK)];
        for planted in [
            "reader@example.org".to_string(),
            "READER@Example.ORG".to_string(),
            "reader%40example.org".to_string(),
            "reader&#64;example.org".to_string(),
            "read\ner@example.org".to_string(),
            format!("{}reader@example.org", "x".repeat(78)),
        ] {
            let body =
                json!({"message": format!("Undeclared agent: TradingStation/0.1 {planted}")});
            let w = status_words(403, body.to_string().as_bytes(), hid);
            assert!(w.starts_with("HTTP 403"), "{w}");
            for part in ["read", "example", "Example", "%40", "@"] {
                assert!(!w.contains(part), "{planted}: {w}");
            }
        }
        let answer = |body: String| {
            ureq::Error::Status(403, ureq::Response::new(403, "Forbidden", &body).unwrap())
        };
        let echoed = json!({"error": format!("blocked: {e}")}).to_string();
        assert_eq!(
            quiet_hiding(answer(echoed), hid),
            "HTTP 403 blocked: [email]"
        );
        let huge = json!({"message": "x".repeat(2 * ERROR_MAX_BYTES as usize)}).to_string();
        assert_eq!(quiet_hiding(answer(huge), &[]), "HTTP 403");
        assert_eq!(
            status_words(503, b"<html>reader@example.org</html>", hid),
            "HTTP 503"
        );
        assert_eq!(hide("no address here", e, EMAIL_MARK), "no address here");
        assert_eq!(hide("a READER@example.org b", e, EMAIL_MARK), "a [email] b");
    }

    #[test]
    fn a_keyed_vendors_error_loses_its_key_before_the_cut() {
        let key = Env::from_text("K=made-up-vendor-key-0001\n")
            .secret("K")
            .unwrap();
        let answer = |body: String| {
            ureq::Error::Status(
                401,
                ureq::Response::new(401, "Unauthorized", &body).unwrap(),
            )
        };
        for at in [0, 100, 110, 119] {
            let body =
                json!({"message": format!("{}{}", "x".repeat(at), key.expose())}).to_string();
            let w = quiet_key(answer(body), &key);
            assert!(w.starts_with("HTTP 401"), "{w}");
            for part in ["made-up", "made", "vendor-key"] {
                assert!(!w.contains(part), "{at}: {w}");
            }
        }
        let body = json!({"error": format!("bad key {}", key.expose().to_uppercase())});
        assert_eq!(
            quiet_key(answer(body.to_string()), &key),
            "HTTP 401 bad key [key]"
        );
    }

    #[test]
    fn an_sec_connection_failure_keeps_its_kind() {
        assert_eq!(
            sec_words("no connection (Dns Failed)"),
            "no connection (Dns Failed)"
        );
        assert_eq!(sec_words("no connection (Io)"), "no connection (Io)");
        assert_eq!(sec_words("no connection ()"), "no connection");
        assert_eq!(
            sec_words("no connection (reader@example.org)"),
            "no connection"
        );
        assert_eq!(
            sec_words("no connection (Dns Failed) reader@example.org"),
            "no connection"
        );
    }

    static REFUSED_TESTS: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn refusals_are_kept_while_env_cannot_be_read() {
        let _one = REFUSED_TESTS.lock().unwrap_or_else(|p| p.into_inner());
        let _ = take_refused();
        let now = Env::from_text("BIGDATA_API_KEY=made-up-bigdata-0003\n");
        let old = Env::from_text("BIGDATA_API_KEY=made-up-bigdata-0002\n");
        noted(
            "bigdata",
            &now.secret("BIGDATA_API_KEY").unwrap(),
            "HTTP 401 bad key".into(),
        );
        noted(
            "bigdata",
            &old.secret("BIGDATA_API_KEY").unwrap(),
            "HTTP 403 old key".into(),
        );
        assert!(refusals_for(None).is_empty());
        assert!(refusals_for(None).is_empty());
        assert_eq!(
            refusals_for(Some(&now)),
            vec![("bigdata", "HTTP 401 bad key".to_string())]
        );
        assert!(refusals_for(Some(&now)).is_empty());
    }

    #[test]
    fn a_late_refusal_of_an_old_key_never_marks_a_new_one() {
        let _one = REFUSED_TESTS.lock().unwrap_or_else(|p| p.into_inner());
        let old = Env::from_text("FINNHUB_API_KEY=made-up-old-key-0001\n");
        let new = Env::from_text("FINNHUB_API_KEY=made-up-new-key-0002\n");
        let none = Env::from_text("");
        let k = old.secret("FINNHUB_API_KEY").unwrap();
        noted("finnhub", &k, "HTTP 401 bad key".into());
        noted("finnhub", &k, "HTTP 429 busy".into());
        let r: Vec<_> = take_refused()
            .into_iter()
            .filter(|(v, ..)| *v == "finnhub")
            .collect();
        assert_eq!(r.len(), 1);
        let (_, why, id) = &r[0];
        assert_eq!(why, "HTTP 401 bad key");
        assert!(!id.contains("made-up"));
        assert!(refused_key_is_current(&old, "finnhub", id));
        assert!(!refused_key_is_current(&new, "finnhub", id));
        assert!(!refused_key_is_current(&none, "finnhub", id));
        assert!(!refused_key_is_current(&old, "bigdata", id));
    }

    #[test]
    fn an_sec_error_keeps_only_its_status_or_a_fixed_line() {
        let answer = |body: String| {
            ureq::Error::Status(403, ureq::Response::new(403, "Forbidden", &body).unwrap())
        };
        for planted in [
            "reader%2Bnews@example.org",
            "reader&#064;example.org",
            "reader&commat;example.org",
            "reader%2540example.org",
        ] {
            let body = json!({"message": format!("Undeclared agent {planted}")}).to_string();
            assert_eq!(
                sec_words(&quiet_hiding(answer(body), &[])),
                "HTTP 403",
                "{planted}"
            );
        }
        assert_eq!(sec_words("HTTP 503"), "HTTP 503");
        assert_eq!(
            sec_words("no connection (Dns Failed) reader@example.org"),
            "no connection"
        );
        assert_eq!(sec_words("not JSON: Other"), "not JSON");
        assert_eq!(
            sec_words("the answer was larger than it should be"),
            "the answer was larger"
        );
        assert_eq!(
            sec_words("anything reader@example.org"),
            "the answer could not be read"
        );
    }

    struct FakeClock {
        start: Instant,
        at: std::sync::Mutex<Duration>,
        step: Duration,
    }

    impl FakeClock {
        fn new(step: Duration) -> Self {
            Self {
                start: Instant::now(),
                at: std::sync::Mutex::new(Duration::ZERO),
                step,
            }
        }
    }

    impl GateClock for FakeClock {
        fn now(&self) -> Instant {
            self.start + *self.at.lock().unwrap()
        }
        fn sleep(&self, d: Duration) {
            *self.at.lock().unwrap() += d.min(self.step);
            std::thread::yield_now();
        }
    }

    fn gate() -> &'static SecGate {
        Box::leak(Box::new(SecGate::new()))
    }

    fn most_in(log: &[Instant], w: Duration) -> usize {
        let mut l = log.to_vec();
        l.sort();
        (0..l.len())
            .map(|i| {
                l[i..]
                    .iter()
                    .take_while(|t| t.duration_since(l[i]) < w)
                    .count()
            })
            .max()
            .unwrap_or(0)
    }

    #[test]
    fn the_sec_gate_holds_two_a_second_and_sixty_a_minute_under_a_burst() {
        let g = gate();
        let clock = FakeClock::new(Duration::from_secs(3600));
        for _ in 0..300 {
            g.pass(&clock).unwrap();
        }
        let log = g.state().log.clone();
        assert_eq!(log.len(), 300);
        assert_eq!(g.sent(), 300);
        assert_eq!(most_in(&log, Duration::from_secs(1)), SEC_PER_SECOND);
        assert_eq!(most_in(&log, Duration::from_secs(60)), SEC_PER_MINUTE);
        let took = log[299].duration_since(log[0]);
        assert!(
            took >= Duration::from_secs(240) && took < Duration::from_secs(300),
            "{took:?}"
        );

        let g = gate();
        let clock = std::sync::Arc::new(FakeClock::new(Duration::from_millis(50)));
        let went = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let threads: Vec<_> = (0..8)
            .map(|_| {
                let (clock, went) = (clock.clone(), went.clone());
                std::thread::spawn(move || {
                    for _ in 0..40 {
                        match g.pass(&*clock) {
                            Ok(()) => {
                                went.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                            }
                            Err(e) => assert_eq!(e, SEC_PACE_FULL),
                        }
                    }
                })
            })
            .collect();
        for t in threads {
            t.join().unwrap();
        }
        let log = g.state().log.clone();
        let went = went.load(std::sync::atomic::Ordering::SeqCst);
        assert!(went >= 120, "{went}");
        assert_eq!(log.len(), went);
        assert_eq!(g.sent(), went as u64);
        assert!(most_in(&log, Duration::from_secs(1)) <= SEC_PER_SECOND);
        assert!(most_in(&log, Duration::from_secs(60)) <= SEC_PER_MINUTE);
    }

    #[test]
    fn a_refusal_stops_every_sec_request_for_fifteen_minutes() {
        for (status, body, refused) in [
            (403, &b"<html>Forbidden</html>"[..], true),
            (429, &b""[..], true),
            (
                503,
                &b"<!DOCTYPE html>\n<html><head><title>SEC.gov | Request Rate Threshold Exceeded</title></head><body>Automated access</body></html>"[..],
                true,
            ),
            (
                200,
                &b"<!DOCTYPE html>\n<html><head><title>SEC.gov | Request Rate Threshold Exceeded</title></head><body>Automated access</body></html>"[..],
                false,
            ),
            (200, &b"<feed></feed>"[..], false),
            (
                200,
                &b"<?xml version=\"1.0\"?><ownershipDocument><footnotes><footnote id=\"F1\">SEC.gov | Request Rate Threshold Exceeded</footnote></footnotes></ownershipDocument>"[..],
                false,
            ),
            (
                200,
                &b"<html><head><title>Q3 results</title></head><body><title>SEC.gov | Request Rate Threshold Exceeded</title></body></html>"[..],
                false,
            ),
            (
                503,
                format!(
                    "<html><head><title>SEC.gov | Request Rate Threshold Exceeded</title></head><body>{}</body></html>",
                    "x".repeat(20_000)
                )
                .as_bytes(),
                false,
            ),
            (404, &b"Not Found"[..], false),
            (503, &b""[..], false),
        ] {
            assert_eq!(sec_refused(status, body), refused, "{status}");
        }
        let g = gate();
        let clock = FakeClock::new(Duration::from_secs(3600));
        g.pass(&clock).unwrap();
        g.block(clock.now(), SEC_BLOCK);
        assert_eq!(g.blocked_for(clock.now()), Some(SEC_BLOCK));
        assert_eq!(g.pass(&clock).unwrap_err(), SEC_NOT_ASKED);
        assert_eq!(g.sent(), 1);
        *clock.at.lock().unwrap() += SEC_BLOCK - Duration::from_secs(1);
        assert_eq!(
            g.reserve(clock.now()),
            Turn::Blocked(Duration::from_secs(1))
        );
        *clock.at.lock().unwrap() += Duration::from_secs(1);
        assert_eq!(g.reserve(clock.now()), Turn::Go);
        assert_eq!(g.sent(), 2);
        *clock.at.lock().unwrap() += Duration::from_secs(5);
        assert_eq!(g.reserve(clock.now()), Turn::Wait(Duration::from_secs(1)));
        assert_eq!(g.sent(), 2);
        g.settle();
        assert_eq!(g.reserve(clock.now()), Turn::Go);
        assert_eq!(g.reserve(clock.now()), Turn::Go);
        g.block(clock.now(), SEC_BLOCK);
        *clock.at.lock().unwrap() += SEC_BLOCK;
        assert_eq!(g.reserve(clock.now()), Turn::Go);
        g.block(clock.now(), SEC_BLOCK);
        g.settle();
        assert!(matches!(g.reserve(clock.now()), Turn::Blocked(_)));
        *clock.at.lock().unwrap() += SEC_BLOCK;
        assert_eq!(g.reserve(clock.now()), Turn::Go);
        *clock.at.lock().unwrap() += SEC_PROBE_MOST - Duration::from_secs(1);
        assert_eq!(g.reserve(clock.now()), Turn::Wait(Duration::from_secs(1)));
        *clock.at.lock().unwrap() += Duration::from_secs(1);
        assert_eq!(g.reserve(clock.now()), Turn::Go);
        let g = gate();
        g.block(Instant::now(), SEC_BLOCK);
        let s = Sec::with_gate("reader@example.org", g).unwrap();
        for e in [
            s.tickers().unwrap_err(),
            s.latest(0).unwrap_err(),
            s.filing_headers(320193, "0000320193-26-000024")
                .unwrap_err(),
        ] {
            assert_eq!(e, SEC_NOT_ASKED);
            assert_eq!(sec_words(&e), SEC_NOT_ASKED);
        }
        assert_eq!(g.sent(), 0);
    }

    #[test]
    fn an_sec_request_goes_only_to_an_address_this_program_makes() {
        for ok in [
            "/files/company_tickers.json",
            "/files/company_tickers_exchange.json",
            "/api/xbrl/companyconcept/CIK0000320193/us-gaap/CommonStockSharesOutstanding.json",
            "/submissions/CIK0000320193.json",
            &news::edgar::latest_path(0),
            "/Archives/edgar/data/320193/000032019326000024/index.json",
        ] {
            assert!(sec_path_ok(ok), "{ok}");
        }
        for bad in [
            "files/x.json",
            "//evil.example/x",
            "/a/../b",
            "/@evil.example",
            "/x%2e%2e",
            "/x y",
            "/x#y",
            "/x\r\nHost: evil",
            &format!("/{}", "a".repeat(300)),
        ] {
            assert!(!sec_path_ok(bad), "{bad}");
        }
        let g = gate();
        let s = Sec::with_gate("reader@example.org", g).unwrap();
        assert_eq!(
            s.document(320193, "0000320193-26-000024", "../x.htm", 10)
                .unwrap_err(),
            SEC_BAD_PATH
        );
        assert_eq!(
            s.filing_headers(320193, "x/../y").unwrap_err(),
            SEC_BAD_PATH
        );
        assert_eq!(g.sent(), 0);
        assert!(s.latest(0).unwrap_err().starts_with("no connection"));
        assert_eq!(g.sent(), 1);
    }

    #[test]
    fn the_sec_contact_email_is_shown_masked() {
        assert_eq!(email_masked("reader@example.org"), "r•••@e•.org");
        assert_eq!(email_masked("j@p.me"), "j•••@p•.me");
        assert_eq!(
            email_masked("someone.long+news@mail.example.co.uk"),
            "s•••@m•.uk"
        );
    }

    #[test]
    fn the_sec_contact_email_is_checked_for_its_shape() {
        for ok in ["a.b@example.org", "me+news@mail.example.com"] {
            assert!(email_ok(ok), "{ok}");
        }
        for bad in [
            "",
            "no-at.example.org",
            "a@b",
            "a b@example.org",
            "a@example.org\r\nX-Evil: 1",
            "<a@example.org>",
            "a\"@example.org",
            "@example.org",
            "a@.example.org",
        ] {
            assert!(!email_ok(bad), "{bad}");
            assert!(Sec::new(bad).is_none());
        }
    }

    #[test]
    fn askj_search_is_bounded_inside_query_and_counted_in_credits() {
        let end = chrono::DateTime::parse_from_rfc3339("2026-11-30T15:00:00Z")
            .unwrap()
            .with_timezone(&chrono::Utc);
        let b = search_body("gold outlook", 7, 20, end);
        assert_eq!(
            b,
            json!({"search_mode": "fast", "response_detail": "standard", "query": {"text": "gold outlook",
                "filters": {"timestamp": {"start": "2026-11-23T15:00:00Z", "end": "2026-11-30T15:00:00Z"}}, "max_chunks": 20}})
        );
        assert!(b.get("max_chunks").is_none());
        assert_eq!(search_body("x", 1, 400, end)["query"]["max_chunks"], 40);
        assert_eq!(search_body("x", 1, 0, end)["query"]["max_chunks"], 1);
        let c = credits(&json!({"premium_news_tokens": 1000, "web_tokens": 1000})).unwrap();
        assert!((c - 10.4).abs() < 1e-9, "{c}");
        assert_eq!(credits(&Value::Null), None);
    }

    #[test]
    fn only_the_service_binary_of_a_release_build_reaches_bigdata() {
        assert_eq!(
            base_for(false, Some("station"), false),
            "https://api.bigdata.com"
        );
        assert_eq!(
            base_for(false, Some("station"), true),
            "https://agents.bigdata.com"
        );
        for (test, exe) in [
            (true, Some("station")),
            (false, Some("api-3f2a9c1d0b7e6a55")),
            (false, Some("web-0a1b2c3d4e5f6789")),
            (false, Some("sandbox")),
            (false, None),
        ] {
            assert_eq!(base_for(test, exe, false), NOWHERE, "{exe:?}");
            assert_eq!(base_for(test, exe, true), NOWHERE, "{exe:?}");
        }
    }

    #[test]
    fn a_failure_is_counted_only_when_bigdata_may_have_billed_it() {
        for e in [
            "HTTP 502 bad gateway",
            "not JSON: TimedOut",
            "no connection (Network Error)",
            "the search did not finish",
        ] {
            assert!(may_have_billed(e), "{e}");
        }
        for e in [
            "no connection (Connection Failed)",
            "no connection (Dns Failed)",
            "HTTP 401 bad key",
            "HTTP 429 slow down",
            "HTTP 400 bad filter",
        ] {
            assert!(!may_have_billed(e), "{e}");
        }
    }

    #[test]
    fn the_company_and_prices_bodies_are_as_written_down() {
        assert_eq!(company_body("NVIDIA"), json!({"query": "NVIDIA"}));
        let end = chrono::NaiveDate::from_ymd_opt(2026, 11, 30).unwrap();
        assert_eq!(
            prices_body("4A6F00", 120, end),
            json!({"identifier": {"type": "rp_entity_id", "value": "4A6F00"},
                   "date_range": {"start": "2026-08-02", "end": "2026-11-30"}})
        );
    }

    #[test]
    fn a_research_run_is_counted_in_credits_with_its_model_tokens_apart() {
        let (c, rest) = research_credits(&json!([
            {"type": "base", "input_tokens": 1200, "output_tokens": 300, "cached_tokens": 100},
            {"type": "search", "content_tier": "premium-news", "tokens_count": 1000, "mode": "fast"},
            {"type": "search", "content_tier": "web", "tokens_count": 1000, "mode": "fast"},
            {"type": "search_endpoint", "endpoint": "volume", "tokens_count": 50},
        ]));
        assert!((c - 10.4).abs() < 1e-9, "{c}");
        assert_eq!(rest, 1650.0);
        assert_eq!(research_credits(&Value::Null), (0.0, 0.0));
    }

    fn made_up_alpaca() -> Alpaca {
        Alpaca {
            id: Env::from_text("K=PKIDLE\n").secret("K").unwrap(),
            secret: Env::from_text("S=idle-secret\n").secret("S").unwrap(),
        }
    }

    #[test]
    fn an_idle_alpaca_stream_wakes_sends_close_and_its_thread_ends_on_stop() {
        use std::net::TcpListener;
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};
        use tungstenite::Message;

        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("ws://{}/v1beta1/news", l.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (tcp, _) = l.accept().unwrap();
            let mut ws = tungstenite::accept(tcp).unwrap();
            ws.send(Message::Text(
                json!([{"T": "success", "msg": "connected"}]).to_string(),
            ))
            .unwrap();
            let mut got_close = false;
            while let Ok(m) = ws.read() {
                if matches!(m, Message::Close(_)) {
                    got_close = true;
                    break;
                }
            }
            got_close
        });
        let keep = Arc::new(AtomicBool::new(true));
        let k2 = Arc::clone(&keep);
        let client = std::thread::spawn(move || {
            alpaca_stream_at(
                &made_up_alpaca(),
                &url,
                &[],
                Duration::from_secs(60),
                &Vec::new,
                &|| k2.load(Ordering::SeqCst),
                &mut |_| {},
            )
        });
        std::thread::sleep(Duration::from_millis(1500));
        assert!(!client.is_finished(), "an idle socket stays open");
        let asked = Instant::now();
        keep.store(false, Ordering::SeqCst);
        let end = client.join().unwrap();
        assert!(asked.elapsed() < Duration::from_millis(2500));
        assert_eq!(end, AlpacaStreamEnd::Stopped);
        assert!(server.join().unwrap(), "the server saw a Close frame");
    }

    #[test]
    fn a_stalled_alpaca_handshake_ends_soon_after_stop() {
        use std::net::TcpListener;
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};

        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("ws://{}/v1beta1/news", l.local_addr().unwrap());
        let held = std::thread::spawn(move || {
            let (tcp, _) = l.accept().unwrap();
            std::thread::sleep(Duration::from_secs(4));
            drop(tcp);
        });
        let keep = Arc::new(AtomicBool::new(true));
        let k2 = Arc::clone(&keep);
        let client = std::thread::spawn(move || {
            alpaca_stream_at(
                &made_up_alpaca(),
                &url,
                &[],
                Duration::from_secs(60),
                &Vec::new,
                &|| k2.load(Ordering::SeqCst),
                &mut |_| {},
            )
        });
        std::thread::sleep(Duration::from_millis(500));
        let asked = Instant::now();
        keep.store(false, Ordering::SeqCst);
        assert_eq!(client.join().unwrap(), AlpacaStreamEnd::Stopped);
        assert!(asked.elapsed() < Duration::from_millis(2500));
        held.join().unwrap();
    }

    #[test]
    fn alpaca_stream_signs_in_subscribes_falls_back_on_405_and_hides_keys() {
        use std::net::TcpListener;
        use std::sync::atomic::{AtomicBool, Ordering};
        use tungstenite::Message;

        let (id, secret) = ("PKMADEUPSTREAM01", "made-up-stream-secret-01");
        let a = Alpaca {
            id: Env::from_text(&format!("K={id}\n")).secret("K").unwrap(),
            secret: Env::from_text(&format!("S={secret}\n"))
                .secret("S")
                .unwrap(),
        };

        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("ws://{}/v1beta1/news", l.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (tcp, _) = l.accept().unwrap();
            let mut ws = tungstenite::accept(tcp).unwrap();
            ws.send(Message::Text(
                json!([{"T": "success", "msg": "connected"}]).to_string(),
            ))
            .unwrap();
            let auth: Value = match ws.read().unwrap() {
                Message::Text(t) => serde_json::from_str(&t).unwrap(),
                m => panic!("expected auth text, got {m:?}"),
            };
            assert_eq!(auth["action"], "auth");
            assert_eq!(auth["key"], id);
            assert_eq!(auth["secret"], secret);
            ws.send(Message::Text(
                json!([{"T": "success", "msg": "authenticated"}]).to_string(),
            ))
            .unwrap();
            let sub1: Value = match ws.read().unwrap() {
                Message::Text(t) => serde_json::from_str(&t).unwrap(),
                m => panic!("expected sub1, got {m:?}"),
            };
            assert_eq!(sub1, json!({"action": "subscribe", "news": ["*"]}));
            ws.send(Message::Text(
                json!([{"T": "error", "code": 405, "msg": "symbol limit exceeded"}]).to_string(),
            ))
            .unwrap();
            let sub2: Value = match ws.read().unwrap() {
                Message::Text(t) => serde_json::from_str(&t).unwrap(),
                m => panic!("expected sub2, got {m:?}"),
            };
            assert_eq!(
                sub2,
                json!({"action": "subscribe", "news": ["AAPL", "NVDA"]})
            );
            ws.send(Message::Text(
                json!([{"T": "subscription", "news": ["AAPL", "NVDA"]}]).to_string(),
            ))
            .unwrap();
            ws.send(Message::Text(
                json!([{
                    "T": "n",
                    "id": 99123,
                    "headline": "Apple unveils new chip in Benzinga wire",
                    "summary": "Fast silicon.",
                    "content": "",
                    "created_at": "2026-12-06T20:00:00Z",
                    "symbols": ["AAPL"],
                    "source": "benzinga",
                    "url": "https://www.benzinga.com/news/99123"
                }])
                .to_string(),
            ))
            .unwrap();
            let _ = ws.read();
        });
        let keep = AtomicBool::new(true);
        let mut events = Vec::new();
        let end = alpaca_stream_at(
            &a,
            &url,
            &["aapl".into(), "NVDA".into()],
            Duration::from_secs(10),
            &|| vec!["AAPL".into()],
            &|| keep.load(Ordering::SeqCst),
            &mut |ev| {
                if matches!(ev, AlpacaStreamEvent::News { .. }) {
                    keep.store(false, Ordering::SeqCst);
                }
                events.push(ev);
            },
        );
        assert_eq!(end, AlpacaStreamEnd::Stopped);
        server.join().unwrap();
        assert_eq!(
            events[0],
            AlpacaStreamEvent::Subscribed {
                all: false,
                symbols: vec!["AAPL".into(), "NVDA".into()]
            }
        );
        match &events[1] {
            AlpacaStreamEvent::News { items, unread } => {
                assert_eq!((items.len(), *unread), (1, 0));
                assert_eq!(items[0].headline.key, "ALPACA|99123");
                assert_eq!(items[0].outlet, "benzinga");
            }
            other => panic!("expected News, got {other:?}"),
        }

        for (code, msg, kind) in [
            (402, format!("auth failed for {id} {secret}"), "refused"),
            (406, "connection limit exceeded".into(), "limit"),
            (409, "insufficient subscription".into(), "plan"),
        ] {
            let l = TcpListener::bind("127.0.0.1:0").unwrap();
            let u = format!("ws://{}/v1beta1/news", l.local_addr().unwrap());
            let srv = std::thread::spawn(move || {
                let (tcp, _) = l.accept().unwrap();
                let mut ws = tungstenite::accept(tcp).unwrap();
                ws.send(Message::Text(
                    json!([{"T": "error", "code": code, "msg": msg}]).to_string(),
                ))
                .unwrap();
            });
            let res = alpaca_stream_at(
                &a,
                &u,
                &[],
                Duration::from_secs(5),
                &Vec::new,
                &|| true,
                &mut |_| {},
            );
            srv.join().unwrap();
            let text = format!("{res:?}");
            assert!(!text.contains(id) && !text.contains(secret), "{text}");
            match (kind, res) {
                ("refused", AlpacaStreamEnd::Refused(_)) => {}
                ("limit", AlpacaStreamEnd::LimitExceeded(_)) => {}
                ("plan", AlpacaStreamEnd::NotIncluded(_)) => {}
                (k, r) => panic!("expected {k}, got {r:?}"),
            }
        }
        let _ = take_refused();
    }
    #[test]
    fn alpaca_stream_refuses_a_message_over_the_cap_before_it_is_held() {
        use std::net::TcpListener;
        use tungstenite::Message;
        let a = Alpaca {
            id: Env::from_text("K=PKMADEUPBIG01\n").secret("K").unwrap(),
            secret: Env::from_text("S=made-up-big-secret\n")
                .secret("S")
                .unwrap(),
        };
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("ws://{}/v1beta1/news", l.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (tcp, _) = l.accept().unwrap();
            let mut ws = tungstenite::accept(tcp).unwrap();
            let big = "x".repeat(PRESS_MAX_BYTES as usize + 1000);
            let _ = ws.send(Message::Text(big));
            let _ = ws.read();
        });
        let end = alpaca_stream_at(
            &a,
            &url,
            &[],
            Duration::from_secs(5),
            &Vec::new,
            &|| true,
            &mut |_| {},
        );
        assert_eq!(end, AlpacaStreamEnd::Closed(TOO_LARGE.into()));
        let _ = server.join();
    }

    #[test]
    fn marketnews_stream_signs_in_follows_what_is_wanted_and_ends_with_a_reason() {
        use std::cell::RefCell;
        use std::net::TcpListener;
        use tungstenite::Message;
        use tungstenite::protocol::{CloseFrame, frame::coding::CloseCode};

        type Ws = tungstenite::WebSocket<std::net::TcpStream>;
        type Talk = fn(&mut Ws);
        let secret = "made-up-live-key-01";
        let key = || {
            Env::from_text(&format!("K={secret}\n"))
                .secret("K")
                .unwrap()
        };
        fn hear(ws: &mut Ws) -> Value {
            loop {
                match ws.read().unwrap() {
                    Message::Text(t) => return serde_json::from_str(&t).unwrap(),
                    Message::Ping(_) => {}
                    m => panic!("expected words, got {m:?}"),
                }
            }
        }
        fn say(ws: &mut Ws, v: Value) {
            ws.send(Message::Text(v.to_string())).unwrap();
        }
        let serve = |talk: Talk| {
            let l = TcpListener::bind("127.0.0.1:0").unwrap();
            let url = format!("ws://{}{MARKETNEWS_LIVE}", l.local_addr().unwrap());
            let server = std::thread::spawn(move || {
                let mut ws = tungstenite::accept(l.accept().unwrap().0).unwrap();
                let hello = hear(&mut ws);
                assert_eq!(
                    hello,
                    json!({"action": "auth", "api_key": "made-up-live-key-01"})
                );
                talk(&mut ws);
                while ws.read().is_ok() {}
            });
            (url, server)
        };
        let run = |url: &str, wanted: &dyn Fn() -> Vec<String>, until: &str| {
            let said = RefCell::new(vec![]);
            let keep = || {
                !said
                    .borrow()
                    .iter()
                    .any(|s| format!("{s:?}").contains(until))
            };
            let end = marketnews_live_at(
                &key(),
                url,
                Duration::from_millis(100),
                wanted,
                &keep,
                &mut |s| said.borrow_mut().push(s),
            );
            (end, said.into_inner())
        };

        // One channel it does not know turns down the whole message: each is then sent alone. What
        // is wanted later takes the place of what no longer is.
        let (url, server) = serve(|ws| {
            say(ws, json!({"type": "welcome", "max_subscriptions": 200}));
            assert_eq!(
                hear(ws),
                json!({"action": "subscribe", "channels": ["ticker:PLMF", "ticker:B@D"]})
            );
            say(ws, json!({"type": "error", "code": "invalid_channel"}));
            for one in ["ticker:PLMF", "ticker:B@D"] {
                assert_eq!(hear(ws), json!({"action": "subscribe", "channels": [one]}));
            }
            say(ws, json!({"type": "error", "code": "invalid_channel"}));
            say(ws, json!({"type": "article", "data": {"id": "art_1"}}));
            assert_eq!(
                hear(ws),
                json!({"action": "unsubscribe", "channels": ["ticker:B@D"]})
            );
            assert_eq!(
                hear(ws),
                json!({"action": "subscribe", "channels": ["keyword:offering"]})
            );
            say(ws, json!({"type": "error", "code": "ws_daily_limit"}));
            say(ws, json!({"type": "article", "data": {"id": "art_2"}}));
        });
        let looks = RefCell::new(0);
        let wanted = || {
            *looks.borrow_mut() += 1;
            let second = if *looks.borrow() > 5 {
                "keyword:offering"
            } else {
                "ticker:B@D"
            };
            vec!["ticker:PLMF".to_string(), second.to_string()]
        };
        let (end, said) = run(&url, &wanted, "art_2");
        server.join().unwrap();
        assert_eq!(end, LiveEnd::Stopped);
        let article = |id: &str| LiveSaid::Article(Box::new(json!({"id": id})));
        assert_eq!(
            said,
            [
                LiveSaid::Following(2),
                article("art_1"),
                LiveSaid::Following(2),
                LiveSaid::UsedUp,
                article("art_2"),
            ]
        );

        fn shut(ws: &mut Ws, code: u16) {
            let why = CloseFrame {
                code: CloseCode::from(code),
                reason: "made-up-live-key-01".into(),
            };
            ws.close(Some(why)).unwrap();
        }
        let talks: [(Talk, LiveEnd); 4] = [
            (|ws| shut(ws, 4001), LiveEnd::Refused),
            (|ws| shut(ws, 4003), LiveEnd::NotIncluded),
            (|ws| shut(ws, 4008), LiveEnd::Taken),
            (
                |ws| shut(ws, 4030),
                LiveEnd::Closed("it closed the connection (4030)".into()),
            ),
        ];
        for (talk, why) in talks {
            let (url, server) = serve(talk);
            let (end, said) = run(&url, &|| vec!["ticker:PLMF".into()], "nothing");
            server.join().unwrap();
            assert_eq!((end, said), (why, vec![]));
        }
    }

    #[test]
    fn alpaca_bars_missing_symbol_becomes_empty_list() {
        let out: serde_json::Value =
            serde_json::from_slice(&alpaca_bars_body("SPY", br#"{"bars":{}}"#).unwrap()).unwrap();
        assert_eq!(out, serde_json::json!({"symbol": "SPY", "bars": []}));
    }

    #[test]
    fn alpaca_trades_query_and_missing_symbol_body_work() {
        let t = chrono::DateTime::parse_from_rfc3339("2026-12-18T14:00:00Z")
            .unwrap()
            .with_timezone(&chrono::Utc);
        let q =
            alpaca_trades_query_feed(t - chrono::Duration::minutes(60), t, 20_000, "iex", "desc")
                .unwrap();
        assert_eq!(
            q,
            "start=2026-12-18T13:00:00Z&end=2026-12-18T14:00:00Z&limit=10000&feed=iex&sort=desc"
        );
        assert!(
            alpaca_trades_query_feed(t, t - chrono::Duration::minutes(1), 100, "iex", "desc")
                .is_err()
        );
        assert!(alpaca_trades_query_feed(t, t, 100, "other", "desc").is_err());
        let out: serde_json::Value =
            serde_json::from_slice(&alpaca_trades_body("NVDA", br#"{"trades":{}}"#).unwrap())
                .unwrap();
        assert_eq!(out, serde_json::json!({"symbol": "NVDA", "trades": []}));
    }
}
