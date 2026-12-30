use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::{Client, Result, Site, cents, count};

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Market {
    pub ticker: String,
    pub event_ticker: String,
    pub title: String,
    pub sub_title: String,
    pub status: String,
    pub yes_bid: Option<f64>,
    pub yes_ask: Option<f64>,
    pub last: Option<f64>,
    pub volume: f64,
    pub volume_24h: f64,
    pub close_time: String,
    pub exchange_index: Option<i64>,
}

impl Market {
    pub fn from_json(m: &Value) -> Option<Market> {
        let ticker = m["ticker"].as_str()?.to_string();
        let text = |k: &str| m[k].as_str().unwrap_or("").to_string();
        // A zero bid or ask is Kalshi's way of saying none.
        let price = |k: &str| cents(&m[k]).filter(|c| *c > 0.0 && *c < 100.0);
        Some(Market {
            ticker,
            event_ticker: text("event_ticker"),
            title: text("title"),
            sub_title: text("yes_sub_title"),
            status: text("status"),
            yes_bid: price("yes_bid_dollars"),
            yes_ask: price("yes_ask_dollars"),
            last: price("last_price_dollars"),
            volume: count(&m["volume_fp"]),
            volume_24h: count(&m["volume_24h_fp"]),
            close_time: text("close_time"),
            exchange_index: m["exchange_index"].as_i64(),
        })
    }

    pub fn ask(&self, yes: bool) -> Option<f64> {
        if yes {
            self.yes_ask
        } else {
            self.yes_bid.map(|b| 100.0 - b)
        }
    }

    pub fn bid(&self, yes: bool) -> Option<f64> {
        if yes {
            self.yes_bid
        } else {
            self.yes_ask.map(|a| 100.0 - a)
        }
    }

    pub fn open(&self) -> bool {
        self.status == "active" || self.status == "open"
    }

    /// It takes no order now, but may again: Kalshi paused it, or it is not open yet.
    pub fn paused(&self) -> bool {
        matches!(self.status.as_str(), "inactive" | "initialized")
    }

    /// Its last trade is behind it.
    pub fn closed(&self) -> bool {
        matches!(
            self.status.as_str(),
            "closed" | "determined" | "disputed" | "amended" | "finalized" | "settled"
        )
    }

    pub fn name(&self) -> String {
        match (self.title.is_empty(), self.sub_title.is_empty()) {
            (false, false) if !self.title.contains(&self.sub_title) => {
                format!("{}: {}", self.title, self.sub_title)
            }
            (false, _) => self.title.clone(),
            (true, false) => self.sub_title.clone(),
            (true, true) => self.ticker.clone(),
        }
    }

    pub fn outcome(&self) -> String {
        [&self.sub_title, &self.title, &self.ticker]
            .into_iter()
            .find(|x| !x.is_empty())
            .cloned()
            .unwrap_or_default()
    }

    pub fn to_json(&self) -> Value {
        json!({
            "ticker": self.ticker,
            "event_ticker": self.event_ticker,
            "name": self.name(),
            "outcome": self.outcome(),
            "status": self.status,
            "yes_bid": self.yes_bid,
            "yes_ask": self.yes_ask,
            "no_bid": self.bid(false),
            "no_ask": self.ask(false),
            "last": self.last,
            "volume": self.volume,
            "volume_24h": self.volume_24h,
            "close_time": self.close_time,
            "exchange_index": self.exchange_index,
        })
    }

    pub fn no_cash(&self, b: Option<&super::Balance>) -> bool {
        self.exchange_index
            .zip(b)
            .and_then(|(i, b)| b.cash_on(i))
            .is_some_and(|c| c <= 0)
    }

    pub fn to_json_with(&self, b: Option<&super::Balance>) -> Value {
        let mut v = self.to_json();
        v["no_cash"] = json!(self.no_cash(b));
        v
    }
}

fn learned(site: Site, raw: &Value) -> Option<Market> {
    super::names::learn(site, raw);
    Market::from_json(raw)
}

pub fn ticker_ok(t: &str) -> bool {
    !t.is_empty()
        && t.len() <= 80
        && t.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.' || c == '_')
}

impl Client {
    pub fn event_title(&self, event_ticker: &str) -> Result<String> {
        if !ticker_ok(event_ticker) {
            return Err("that is not a Kalshi event".into());
        }
        let v = self.get(&format!("/events/{event_ticker}?exclude_markets=true"))?;
        super::names::learn_event(self.site(), &v["event"]);
        v["event"]["title"]
            .as_str()
            .filter(|t| !t.is_empty())
            .map(str::to_string)
            .ok_or_else(|| format!("Kalshi named no title for {event_ticker}"))
    }

    /// A series' own words: title, how often, its settlement sources and its
    /// contract terms. Links are Kalshi's, kept only when http or https.
    pub fn series_terms(&self, series: &str) -> Result<Value> {
        if !ticker_ok(series) {
            return Err("that is not a Kalshi series".into());
        }
        let v = self.get(&format!("/series/{series}"))?;
        let s = &v["series"];
        let link = |x: &Value| {
            x.as_str()
                .map(str::trim)
                .filter(|u| u.starts_with("https://") || u.starts_with("http://"))
                .map(str::to_string)
        };
        let sources: Vec<Value> = super::list(s, "settlement_sources")
            .iter()
            .filter_map(|x| {
                let name = x["name"].as_str().map(str::trim).filter(|n| !n.is_empty());
                let url = link(&x["url"]);
                (name.is_some() || url.is_some()).then(|| json!({"name": name, "url": url}))
            })
            .collect();
        let text = |k: &str| s[k].as_str().map(str::trim).filter(|t| !t.is_empty());
        Ok(json!({
            "ticker": series,
            "title": text("title"),
            "category": text("category"),
            "frequency": text("frequency"),
            "every": text("frequency").map(every),
            "settlement_sources": sources,
            "contract_url": link(&s["contract_url"]),
            "contract_terms_url": link(&s["contract_terms_url"]),
        }))
    }

    pub fn instrument(&self, ticker: &str) -> Result<(Market, Value)> {
        if !ticker_ok(ticker) {
            return Err("that is not a Kalshi ticker".into());
        }
        let v = self.get(&format!("/markets/{ticker}"))?;
        let raw = &v["market"];
        let m =
            learned(self.site(), raw).ok_or_else(|| format!("Kalshi has no market {ticker}"))?;
        let text = |k: &str| raw[k].as_str().map(str::trim).filter(|t| !t.is_empty());
        let rules: Vec<&str> = ["rules_primary", "rules_secondary"]
            .into_iter()
            .filter_map(text)
            .collect();
        let opened = text("open_time")
            .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
            .map(|t| t.timestamp());
        Ok((
            m,
            json!({"no_outcome": text("no_sub_title"), "rules": rules, "open_ts": opened, "result": text("result"),
                "early_close": text("early_close_condition"), "floor_strike": raw["floor_strike"].as_f64(),
                "cap_strike": raw["cap_strike"].as_f64(), "strike_type": text("strike_type")}),
        ))
    }

    pub fn market(&self, ticker: &str) -> Result<Market> {
        if !ticker_ok(ticker) {
            return Err("that is not a Kalshi ticker".into());
        }
        let v = self.get(&format!("/markets/{ticker}"))?;
        learned(self.site(), &v["market"]).ok_or_else(|| format!("Kalshi has no market {ticker}"))
    }

    pub fn markets(&self, tickers: &[String]) -> Result<Vec<Market>> {
        if tickers.is_empty() {
            return Ok(vec![]);
        }
        let list: Vec<&str> = tickers
            .iter()
            .map(String::as_str)
            .filter(|t| ticker_ok(t))
            .collect();
        let mut out = vec![];
        for page in list.chunks(100) {
            let v = self.get(&format!(
                "/markets?tickers={}&limit={}",
                page.join(","),
                page.len()
            ))?;
            out.extend(
                super::list(&v, "markets")
                    .iter()
                    .filter_map(|m| learned(self.site(), m)),
            );
        }
        Ok(out)
    }

    fn open_markets(&self, query: &str) -> Result<Vec<Market>> {
        let v = self.get(&format!("/markets?status=open&limit=200{query}"))?;
        Ok(super::list(&v, "markets")
            .iter()
            .filter_map(|m| learned(self.site(), m))
            .collect())
    }
}

type OpenMarkets = HashMap<Site, (Instant, Vec<Market>)>;
static OPEN: Mutex<Option<OpenMarkets>> = Mutex::new(None);
const OPEN_FOR: Duration = Duration::from_secs(600);
const OPEN_PAGES: usize = 5;

fn all_open(c: &Client) -> Result<Vec<Market>> {
    if let Some((at, m)) = OPEN
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .as_ref()
        .and_then(|h| h.get(&c.site()))
        && at.elapsed() < OPEN_FOR
    {
        return Ok(m.clone());
    }
    let mut out = vec![];
    let mut cursor = String::new();
    for _ in 0..OPEN_PAGES {
        let v = c.get(&format!(
            "/markets?status=open&limit=1000&mve_filter=exclude{}",
            if cursor.is_empty() {
                String::new()
            } else {
                format!("&cursor={cursor}")
            }
        ))?;
        out.extend(
            super::list(&v, "markets")
                .iter()
                .filter_map(|m| learned(c.site(), m)),
        );
        match v["cursor"].as_str() {
            Some(n)
                if !n.is_empty()
                    && n.chars()
                        .all(|c| c.is_ascii_alphanumeric() || "-_=".contains(c)) =>
            {
                cursor = n.to_string()
            }
            _ => break,
        }
    }
    OPEN.lock()
        .unwrap_or_else(|p| p.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(c.site(), (Instant::now(), out.clone()));
    Ok(out)
}

pub fn open_markets_all(c: &Client) -> Result<Vec<Market>> {
    all_open(c)
}

pub fn search(c: &Client, q: &str) -> Result<Vec<Market>> {
    search_markets(c, q).map(|(m, _)| m)
}

pub fn search_markets(c: &Client, q: &str) -> Result<(Vec<Market>, Option<usize>)> {
    let q = q.trim();
    if q.is_empty() {
        return Ok((vec![], None));
    }
    let mut looked = None;
    let mut found: Vec<Market> = vec![];
    let upper = q.to_ascii_uppercase();
    if ticker_ok(&upper) && upper.chars().any(|c| c.is_ascii_alphabetic()) {
        if let Ok(m) = c.market(&upper) {
            found.push(m);
        }
        for k in ["event_ticker", "series_ticker"] {
            if let Ok(ms) = c.open_markets(&format!("&{k}={upper}")) {
                found.extend(ms);
            }
        }
    }
    if found.is_empty() {
        let words: Vec<String> = q
            .to_lowercase()
            .split_whitespace()
            .map(str::to_string)
            .collect();
        let all = all_open(c)?;
        looked = Some(all.len());
        found = matching(&all, &words);
    }
    found.sort_by(|a, b| b.volume_24h.total_cmp(&a.volume_24h));
    found.dedup_by(|a, b| a.ticker == b.ticker);
    found.truncate(30);
    Ok((found, looked))
}

fn matching(all: &[Market], words: &[String]) -> Vec<Market> {
    all.iter()
        .filter(|m| {
            let hay = format!("{} {} {}", m.title, m.sub_title, m.ticker).to_lowercase();
            words.iter().all(|w| hay.contains(w.as_str()))
        })
        .cloned()
        .collect()
}

pub fn looked_words(n: usize) -> String {
    if n >= OPEN_PAGES * 1000 {
        format!(
            "Looked at the {} newest of Kalshi's open markets; any older one is not looked at.",
            thousands(n)
        )
    } else {
        format!("Looked at all {} of Kalshi's open markets.", thousands(n))
    }
}

fn thousands(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Category {
    pub name: String,
    pub tags: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Series {
    pub ticker: String,
    pub title: String,
    pub category: String,
    pub frequency: String,
    pub tags: Vec<String>,
    pub volume: f64,
}

impl Series {
    pub fn from_json(v: &Value) -> Option<Series> {
        let ticker = v["ticker"].as_str().filter(|t| ticker_ok(t))?.to_string();
        let text = |k: &str| v[k].as_str().unwrap_or("").trim().to_string();
        Some(Series {
            ticker,
            title: text("title"),
            category: text("category"),
            frequency: text("frequency"),
            tags: strings(&v["tags"]),
            volume: count(&v["volume_fp"]),
        })
    }

    pub fn recurring(&self) -> bool {
        recurring(&self.frequency)
    }

    pub fn to_json(&self) -> Value {
        json!({
            "ticker": self.ticker,
            "title": if self.title.is_empty() { &self.ticker } else { &self.title },
            "category": self.category,
            "frequency": self.frequency,
            "every": every(&self.frequency),
            "tags": self.tags,
            "volume": self.volume,
            "recurring": self.recurring(),
        })
    }
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

pub fn recurring(frequency: &str) -> bool {
    matches!(frequency, "fifteen_min" | "hourly" | "daily")
}

pub fn every(frequency: &str) -> String {
    match frequency {
        "fifteen_min" => "15 min".into(),
        "annual" => "yearly".into(),
        "one_off" => "one-off".into(),
        f => f.replace('_', " "),
    }
}

fn often_rank(frequency: &str) -> usize {
    [
        "fifteen_min",
        "hourly",
        "daily",
        "weekly",
        "monthly",
        "quarterly",
        "annual",
    ]
    .iter()
    .position(|f| *f == frequency)
    .unwrap_or(7)
}

fn often_words(frequency: &str) -> &'static str {
    match frequency {
        "fifteen_min" => "15 15m 15min min mins minute minutes fifteen",
        "hourly" => "hourly hour hours 1h",
        "daily" => "daily day",
        "weekly" => "weekly week",
        "monthly" => "monthly month",
        "quarterly" => "quarterly quarter",
        "annual" => "annual yearly year",
        "one_off" => "one off",
        _ => "",
    }
}

const ALIKE: [(&str, &str); 5] = [
    ("btc", "bitcoin"),
    ("eth", "ethereum"),
    ("sol", "solana"),
    ("doge", "dogecoin"),
    ("xrp", "ripple"),
];

fn tokens(s: &str) -> Vec<String> {
    s.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|t| !t.is_empty())
        .map(str::to_string)
        .collect()
}

fn series_score(s: &Series, words: &[String]) -> Option<u32> {
    let mut hay = tokens(&format!(
        "{} {} {} {}",
        s.title,
        s.tags.join(" "),
        s.category,
        often_words(&s.frequency)
    ));
    let alike: Vec<String> = ALIKE
        .iter()
        .filter_map(|(a, b)| {
            if hay.iter().any(|t| t == a) {
                Some(b.to_string())
            } else if hay.iter().any(|t| t == b) {
                Some(a.to_string())
            } else {
                None
            }
        })
        .collect();
    hay.extend(alike);
    let ticker = s.ticker.to_lowercase();
    let mut score = 0;
    for w in words {
        let part = !w.chars().all(|c| c.is_ascii_digit());
        if hay.iter().any(|t| t == w) {
            score += 2;
        } else if part
            && (hay.iter().any(|t| t.starts_with(w.as_str())) || ticker.contains(w.as_str()))
        {
            score += 1;
        } else {
            return None;
        }
    }
    Some(score)
}

pub fn series_matching(all: &[Series], q: &str) -> Vec<Series> {
    let words = tokens(q);
    if words.is_empty() {
        return vec![];
    }
    let mut found: Vec<(u32, &Series)> = all
        .iter()
        .filter_map(|s| series_score(s, &words).map(|n| (n, s)))
        .collect();
    found.sort_by(|(a, x), (b, y)| {
        b.cmp(a)
            .then(often_rank(&x.frequency).cmp(&often_rank(&y.frequency)))
            .then(y.volume.total_cmp(&x.volume))
            .then(x.title.cmp(&y.title))
    });
    found.into_iter().map(|(_, s)| s.clone()).collect()
}

pub fn by_often(list: &mut [Series]) {
    list.sort_by(|x, y| {
        often_rank(&x.frequency)
            .cmp(&often_rank(&y.frequency))
            .then(y.volume.total_cmp(&x.volume))
            .then(x.title.cmp(&y.title))
    });
}

pub const FIND_FOR: Duration = Duration::from_secs(3600);

#[derive(Clone, Debug)]
pub struct Kept<T> {
    pub at: Instant,
    pub read_at: chrono::DateTime<chrono::Utc>,
    pub value: T,
}

type Key = (Site, String, String);
type Shelf<T> = Mutex<Option<HashMap<Key, Kept<T>>>>;
type Gate = std::sync::Arc<Mutex<()>>;

static CATEGORIES: Shelf<Vec<Category>> = Mutex::new(None);
static SERIES: Shelf<SeriesList> = Mutex::new(None);
static ONE_SERIES: Shelf<Series> = Mutex::new(None);
static GATES: Mutex<Option<HashMap<Key, Gate>>> = Mutex::new(None);
#[derive(Clone)]
struct Plan {
    at: Instant,
    groups: Vec<Vec<String>>,
    skipped: Vec<String>,
    untagged: Option<usize>,
}
static PLANS: Mutex<Option<HashMap<Key, Plan>>> = Mutex::new(None);

#[derive(Clone, Debug, PartialEq)]
pub struct SeriesList {
    pub series: Vec<Series>,
    pub by_tags: bool,
    pub skipped: Vec<String>,
    pub untagged: Option<usize>,
}

impl SeriesList {
    pub fn edge_words(&self, name: &str) -> Option<String> {
        if !self.by_tags {
            return None;
        }
        let mut out = vec![match self.untagged {
            Some(0) => String::new(),
            Some(1) => format!("1 series in {name} has no tag, so it cannot be listed"),
            Some(n) => format!("{n} series in {name} have no tag, so they cannot be listed"),
            None => format!(
                "series in {name} with no tag cannot be listed (how many could not be read)"
            ),
        }];
        if !self.skipped.is_empty() {
            out.push(format!(
                "Kalshi's answer for {} {} is too big to read, so {} series are not listed",
                if self.skipped.len() == 1 {
                    "tag"
                } else {
                    "tags"
                },
                self.skipped.join(", "),
                if self.skipped.len() == 1 {
                    "its"
                } else {
                    "their"
                }
            ));
        }
        out.retain(|x| !x.is_empty());
        (!out.is_empty()).then(|| format!("{}.", out.join("; ")))
    }
}

#[derive(serde::Deserialize)]
struct TagsOnly {
    #[serde(default)]
    series: Option<Vec<OnlyTags>>,
}

#[derive(serde::Deserialize)]
struct OnlyTags {
    #[serde(default)]
    tags: Option<Vec<serde::de::IgnoredAny>>,
}

const COUNT_MOST: u64 = 64 << 20;

fn count_untagged(c: &Client, category: &str) -> Option<usize> {
    pace();
    let v: TagsOnly = c
        .read_large(&format!("/series?category={}", enc(category)), COUNT_MOST)
        .ok()?;
    Some(
        v.series?
            .iter()
            .filter(|s| s.tags.as_ref().is_none_or(|t| t.is_empty()))
            .count(),
    )
}

fn key(c: &Client, name: &str) -> (Site, String, String) {
    (c.site(), c.base().to_string(), name.to_string())
}

fn kept<T: Clone>(shelf: &Shelf<T>, k: &(Site, String, String)) -> Option<Kept<T>> {
    shelf
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .as_ref()
        .and_then(|h| h.get(k))
        .filter(|x| x.at.elapsed() < FIND_FOR)
        .cloned()
}

fn keep<T: Clone>(shelf: &Shelf<T>, k: (Site, String, String), value: T) -> Kept<T> {
    let x = Kept {
        at: Instant::now(),
        read_at: chrono::Utc::now(),
        value,
    };
    let mut h = shelf.lock().unwrap_or_else(|p| p.into_inner());
    let h = h.get_or_insert_with(HashMap::new);
    h.retain(|_, v| v.at.elapsed() < FIND_FOR);
    h.insert(k, x.clone());
    x
}

fn gate(k: &(Site, String, String)) -> std::sync::Arc<Mutex<()>> {
    let mut g = GATES.lock().unwrap_or_else(|p| p.into_inner());
    let g = g.get_or_insert_with(HashMap::new);
    if g.len() > 2000 {
        g.clear();
    }
    g.entry(k.clone()).or_default().clone()
}

fn kept_or<T: Clone>(
    shelf: &Shelf<T>,
    k: (Site, String, String),
    read: impl FnOnce() -> Result<T>,
) -> Result<Kept<T>> {
    if let Some(x) = kept(shelf, &k) {
        return Ok(x);
    }
    let g = gate(&k);
    let _one = g.lock().unwrap_or_else(|p| p.into_inner());
    if let Some(x) = kept(shelf, &k) {
        return Ok(x);
    }
    Ok(keep(shelf, k, read()?))
}

fn enc(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

fn pace() {
    if !cfg!(any(test, feature = "fake")) {
        std::thread::sleep(Duration::from_millis(150));
    }
}

fn read_categories(c: &Client) -> Result<Vec<Category>> {
    let v = c.get("/search/tags_by_categories")?;
    let m = v["tags_by_categories"]
        .as_object()
        .ok_or("Kalshi named no categories")?;
    Ok(m.iter()
        .filter(|(k, _)| !k.trim().is_empty())
        .map(|(k, t)| Category {
            name: k.clone(),
            tags: strings(t)
                .into_iter()
                .filter(|t| !t.contains(','))
                .collect(),
        })
        .collect())
}

pub fn categories(c: &Client) -> Result<Kept<Vec<Category>>> {
    kept_or(&CATEGORIES, key(c, ""), || read_categories(c))
}

/// Reads the categories and each one's series again, one at a time, and
/// keeps each list as it comes in place of the one kept: a search meanwhile
/// is answered from the list kept before. Says how many categories could
/// not be read.
pub fn renew_series(c: &Client) -> Result<usize> {
    let cats = read_categories(c)?;
    keep(&CATEGORIES, key(c, ""), cats.clone());
    let mut missed = 0;
    for cat in &cats {
        pace();
        let k = key(c, &cat.name);
        let g = gate(&k);
        let _one = g.lock().unwrap_or_else(|p| p.into_inner());
        match read_category(c, cat) {
            Ok(list) => {
                keep(&SERIES, k, list);
            }
            Err(_) => missed += 1,
        }
    }
    Ok(missed)
}

fn category(c: &Client, name: &str) -> Result<Category> {
    categories(c)?
        .value
        .into_iter()
        .find(|k| k.name == name)
        .ok_or_else(|| format!("Kalshi has no category {name}"))
}

fn read_series(
    c: &Client,
    category: &str,
    tags: Option<&[String]>,
) -> std::result::Result<Vec<Series>, super::Fail> {
    let tags = tags.map_or(String::new(), |t| format!("&tags={}", enc(&t.join(","))));
    let v = c.read(&format!(
        "/series?category={}{tags}&include_volume=true",
        enc(category)
    ))?;
    Ok(super::list(&v, "series")
        .iter()
        .filter_map(Series::from_json)
        .collect())
}

fn too_big(f: &super::Fail) -> bool {
    let cut = [
        "Kalshi's answer was not what it should be",
        "Kalshi's answer could not be read",
    ];
    matches!(f, super::Fail::Unclear(w) if cut.contains(&w.as_str()))
}

fn read_by_tags(
    c: &Client,
    category: &str,
    tags: &[String],
    out: &mut Vec<Series>,
    plan: &mut Plan,
    depth: usize,
) -> Result<()> {
    pace();
    match read_series(c, category, Some(tags)) {
        Ok(s) => {
            out.extend(s);
            plan.groups.push(tags.to_vec());
            Ok(())
        }
        Err(e) if !too_big(&e) => Err(e.words()),
        Err(_) if tags.len() < 2 || depth >= 6 => {
            plan.skipped.extend(tags.iter().cloned());
            Ok(())
        }
        Err(_) => {
            let (a, b) = tags.split_at(tags.len() / 2);
            read_by_tags(c, category, a, out, plan, depth + 1)?;
            read_by_tags(c, category, b, out, plan, depth + 1)
        }
    }
}

fn read_category(c: &Client, cat: &Category) -> Result<SeriesList> {
    let k = key(c, &cat.name);
    let kept = PLANS
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .as_ref()
        .and_then(|h| h.get(&k).cloned())
        .filter(|p| p.at.elapsed() < FIND_FOR);
    let mut out = vec![];
    let plan = match kept {
        Some(plan) => {
            for g in &plan.groups {
                pace();
                out.extend(read_series(c, &cat.name, Some(g)).map_err(|f| f.words())?);
            }
            plan
        }
        None => match read_series(c, &cat.name, None) {
            Ok(s) => {
                return Ok(SeriesList {
                    series: s,
                    by_tags: false,
                    skipped: vec![],
                    untagged: None,
                });
            }
            Err(e) if cat.tags.is_empty() || !too_big(&e) => return Err(e.words()),
            Err(_) => {
                let mut plan = Plan {
                    at: Instant::now(),
                    groups: vec![],
                    skipped: vec![],
                    untagged: None,
                };
                read_by_tags(c, &cat.name, &cat.tags, &mut out, &mut plan, 0)?;
                plan.untagged = count_untagged(c, &cat.name);
                PLANS
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .get_or_insert_with(HashMap::new)
                    .insert(k, plan.clone());
                plan
            }
        },
    };
    let mut seen = std::collections::HashSet::new();
    out.retain(|s| seen.insert(s.ticker.clone()));
    Ok(SeriesList {
        series: out,
        by_tags: true,
        skipped: plan.skipped,
        untagged: plan.untagged,
    })
}

pub fn series_of(c: &Client, name: &str) -> Result<Kept<SeriesList>> {
    let cat = category(c, name)?;
    kept_or(&SERIES, key(c, &cat.name), || read_category(c, &cat))
}

pub struct AllSeries {
    pub series: Vec<Series>,
    pub missed: Vec<(String, String)>,
    pub by_tags: Vec<String>,
    pub read_at: Option<chrono::DateTime<chrono::Utc>>,
    pub edges: Vec<String>,
}

pub fn all_series(root: &std::path::Path, c: &Client) -> Result<AllSeries> {
    let cats = categories(c)?.value;
    let queue = Mutex::new(cats.iter().map(|k| k.name.clone()).collect::<Vec<_>>());
    let lists = Mutex::new(vec![]);
    let until = c.until.get();
    let paced = &c.paced;
    let site = c.site();
    std::thread::scope(|s| {
        for _ in 0..3 {
            s.spawn(|| {
                let work = || {
                    let Ok(c) = super::reader::open(root, site) else {
                        return;
                    };
                    loop {
                        let Some(name) = queue.lock().unwrap_or_else(|p| p.into_inner()).pop()
                        else {
                            return;
                        };
                        let fresh = kept(&SERIES, &key(&c, &name)).is_none();
                        let r = series_of(&c, &name);
                        lists
                            .lock()
                            .unwrap_or_else(|p| p.into_inner())
                            .push((name, r));
                        if fresh {
                            pace();
                        }
                    }
                };
                super::pace::paced_as(paced.clone(), || match until {
                    Some(u) => super::until(u, work),
                    None => work(),
                })
            });
        }
    });
    let mut lists = lists.into_inner().unwrap_or_else(|p| p.into_inner());
    for k in &cats {
        if !lists.iter().any(|(n, _)| *n == k.name) {
            lists.push((k.name.clone(), Err("not read".into())));
        }
    }
    let order = |n: &str| cats.iter().position(|k| k.name == n);
    lists.sort_by_key(|(n, _)| order(n));
    let mut out = AllSeries {
        series: vec![],
        missed: vec![],
        by_tags: vec![],
        read_at: None,
        edges: vec![],
    };
    let mut seen = std::collections::HashSet::new();
    for (name, r) in lists {
        match r {
            Ok(k) => {
                out.read_at = Some(out.read_at.map_or(k.read_at, |a| a.min(k.read_at)));
                out.edges.extend(k.value.edge_words(&name));
                if k.value.by_tags {
                    out.by_tags.push(name);
                }
                for s in k.value.series {
                    if seen.insert(s.ticker.clone()) {
                        out.series.push(s);
                    }
                }
            }
            Err(e) => out.missed.push((name, e)),
        }
    }
    Ok(out)
}

pub fn one_series(c: &Client, ticker: &str) -> Result<Series> {
    if !ticker_ok(ticker) {
        return Err("that is not a Kalshi series".into());
    }
    let held = SERIES
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .as_ref()
        .and_then(|h| {
            h.iter()
                .filter(|((site, base, _), v)| {
                    *site == c.site() && base.as_str() == c.base() && v.at.elapsed() < FIND_FOR
                })
                .find_map(|(_, v)| v.value.series.iter().find(|s| s.ticker == ticker).cloned())
        });
    if let Some(s) = held {
        return Ok(s);
    }
    kept_or(&ONE_SERIES, key(c, ticker), || {
        let v = c.get(&format!("/series/{ticker}"))?;
        Series::from_json(&v["series"]).ok_or_else(|| format!("Kalshi has no series {ticker}"))
    })
    .map(|k| k.value)
}

#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    pub event_ticker: String,
    pub title: String,
    pub sub_title: String,
    pub markets: Vec<Market>,
    pub more: usize,
}

pub const EVENT_MARKETS: usize = 30;

impl Event {
    fn closes(&self) -> &str {
        self.markets
            .iter()
            .map(|m| m.close_time.as_str())
            .min()
            .unwrap_or("")
    }
}

fn cursor_ok(n: &str) -> bool {
    !n.is_empty()
        && n.len() <= 400
        && n.chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_=".contains(c))
}

pub fn series_events(c: &Client, series: &str, cursor: &str) -> Result<(Vec<Event>, String)> {
    if !ticker_ok(series) {
        return Err("that is not a Kalshi series".into());
    }
    if !cursor.is_empty() && !cursor_ok(cursor) {
        return Err("that is not a Kalshi cursor".into());
    }
    let at = |limit: usize| {
        c.get(&format!(
            "/events?status=open&series_ticker={series}&with_nested_markets=true&limit={limit}{}",
            if cursor.is_empty() {
                String::new()
            } else {
                format!("&cursor={cursor}")
            }
        ))
    };
    let v = at(8).or_else(|_| at(2))?;
    let mut events: Vec<Event> = super::list(&v, "events")
        .iter()
        .filter_map(|e| {
            let event_ticker = e["event_ticker"].as_str().filter(|t| ticker_ok(t))?;
            super::names::learn_event(c.site(), e);
            let mut markets: Vec<Market> = super::list(e, "markets")
                .iter()
                .filter_map(|m| learned(c.site(), m))
                .filter(Market::open)
                .collect();
            let n = markets.len();
            if n > EVENT_MARKETS {
                let mut by: Vec<f64> = markets.iter().map(|m| m.volume).collect();
                by.sort_by(|a, b| b.total_cmp(a));
                let floor = by[EVENT_MARKETS - 1];
                let mut above: Vec<usize> = Vec::new();
                let mut tied: Vec<usize> = Vec::new();
                for (i, m) in markets.iter().enumerate() {
                    if m.volume > floor {
                        above.push(i);
                    } else if m.volume == floor {
                        tied.push(i);
                    }
                }
                let center = if !above.is_empty() {
                    above.iter().sum::<usize>() / above.len()
                } else {
                    n / 2
                };
                let tie_key = |i: usize| {
                    let m = &markets[i];
                    let px = m
                        .last
                        .or_else(|| m.yes_bid.zip(m.yes_ask).map(|(b, a)| (b + a) / 2.0))
                        .or(m.yes_bid)
                        .or(m.yes_ask);
                    let no_quote = px.is_none();
                    let atm_dist = px.map_or(f64::INFINITY, |p| (p - 50.0).abs());
                    (no_quote, atm_dist, i.abs_diff(center), i)
                };
                tied.sort_by(|&a, &b| {
                    let ka = tie_key(a);
                    let kb = tie_key(b);
                    ka.0.cmp(&kb.0)
                        .then_with(|| ka.1.total_cmp(&kb.1))
                        .then_with(|| ka.2.cmp(&kb.2))
                        .then_with(|| ka.3.cmp(&kb.3))
                });
                let mut keep = vec![false; n];
                for i in &above {
                    keep[*i] = true;
                }
                for i in tied
                    .into_iter()
                    .take(EVENT_MARKETS.saturating_sub(above.len()))
                {
                    keep[i] = true;
                }
                let mut idx = 0;
                markets.retain(|_| {
                    let ok = keep[idx];
                    idx += 1;
                    ok
                });
            }
            let text = |k: &str| e[k].as_str().unwrap_or("").trim().to_string();
            (!markets.is_empty()).then(|| Event {
                event_ticker: event_ticker.to_string(),
                title: text("title"),
                sub_title: text("sub_title"),
                more: n - markets.len(),
                markets,
            })
        })
        .collect();
    events.sort_by(|a, b| a.closes().cmp(b.closes()));
    let next = v["cursor"]
        .as_str()
        .filter(|n| cursor_ok(n))
        .unwrap_or("")
        .to_string();
    Ok((events, next))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(v: Value) -> Market {
        Market::from_json(&v).unwrap()
    }

    #[test]
    fn prices_read_in_cents_and_the_no_side_is_the_other_side_of_yes() {
        let x = m(
            json!({"ticker": "KXFED-25DEC-C", "title": "Fed cuts in Dec", "status": "active",
            "yes_bid_dollars": "0.6100", "yes_ask_dollars": "0.6300", "last_price_dollars": "0.6200",
            "volume_fp": "48000.00", "volume_24h_fp": "900.00", "close_time": "2026-12-10T19:00:00Z"}),
        );
        assert_eq!(
            (x.yes_bid, x.yes_ask, x.last),
            (Some(61.0), Some(63.0), Some(62.0))
        );
        assert_eq!(x.ask(false), Some(39.0));
        assert_eq!(x.bid(false), Some(37.0));
        assert!(x.open());
        let none =
            m(json!({"ticker": "T", "yes_bid_dollars": "0.0000", "yes_ask_dollars": "1.0000"}));
        assert_eq!((none.yes_bid, none.yes_ask), (None, None));
    }

    #[test]
    fn words_match_every_word_in_title_outcome_or_ticker() {
        let all = vec![
            m(
                json!({"ticker": "KXFEDDECISION-25DEC-C25", "title": "Fed decision in December", "yes_sub_title": "Cut 25bps"}),
            ),
            m(
                json!({"ticker": "KXFEDDECISION-25DEC-H0", "title": "Fed decision in December", "yes_sub_title": "Hold"}),
            ),
            m(
                json!({"ticker": "KXBTCD-25DEC0517-T60000", "title": "Bitcoin price today", "yes_sub_title": "$60,000 or above"}),
            ),
        ];
        let w = |q: &str| q.split(' ').map(str::to_string).collect::<Vec<_>>();
        assert_eq!(matching(&all, &w("fed december")).len(), 2);
        assert_eq!(matching(&all, &w("fed hold")).len(), 1);
        assert_eq!(matching(&all, &w("kxbtcd")).len(), 1);
        assert!(ticker_ok("KXBTCD-25DEC0517-T60000.99"));
        assert!(!ticker_ok("a b") && !ticker_ok("../x") && !ticker_ok(""));
    }

    use crate::fake::Fake;

    fn finder() -> (tempfile::TempDir, Fake, Client) {
        use ed25519_dalek::pkcs8::EncodePrivateKey as _;
        let d = tempfile::tempdir().unwrap();
        let pem = ed25519_dalek::SigningKey::from_bytes(&[5; 32])
            .to_pkcs8_pem(Default::default())
            .unwrap()
            .to_string();
        crate::save_key(
            d.path(),
            Site::Demo,
            "0b5d3c1e-1111-4222-8333-444455556666",
            &pem,
        )
        .unwrap();
        let fake = Fake::start();
        fake.finder();
        crate::fake::point(d.path(), &fake.base);
        let c = Client::open(d.path(), Site::Demo).unwrap();
        (d, fake, c)
    }

    fn reads(fake: &Fake, start: &str) -> usize {
        let log = &fake.state.lock().unwrap().log;
        log.iter().filter(|(_, p, _)| p.starts_with(start)).count()
    }

    fn tickers(found: &[Series]) -> Vec<&str> {
        found.iter().map(|s| s.ticker.as_str()).collect()
    }

    #[test]
    fn series_words_find_the_fifteen_minute_ones_and_alike_names() {
        let (d, _fake, c) = finder();
        let all = all_series(d.path(), &c).unwrap();
        assert!(all.missed.is_empty(), "{:?}", all.missed);
        for q in ["15", "15m", "15 min", "fifteen", "15-minute", "15MIN"] {
            let found = series_matching(&all.series, q);
            assert!(
                !found.is_empty() && found.iter().all(|s| s.frequency == "fifteen_min"),
                "{q}: {:?}",
                tickers(&found)
            );
            assert_eq!(found.len(), 3, "{q}");
        }
        for q in ["btc", "bitcoin", "BTC 15", "bitcoin 15 min"] {
            let found = series_matching(&all.series, q);
            assert!(tickers(&found).contains(&"KXBTC15M"), "{q}");
        }
        assert_eq!(series_matching(&all.series, "btc 15")[0].ticker, "KXBTC15M");
        assert_eq!(
            series_matching(&all.series, "bitcoin 15 min")[0].ticker,
            "KXBTC15M"
        );
        let eth = series_matching(&all.series, "eth");
        assert_eq!(eth[0].ticker, "KXETH15M");
        assert!(
            !tickers(&eth).contains(&"KXNLCRYPTO"),
            "Netherlands, whether"
        );
        assert!(tickers(&series_matching(&all.series, "ethereum")).contains(&"KXETH15M"));
        assert_eq!(series_matching(&all.series, "gold")[0].ticker, "KXGOLD15M");
        assert_eq!(
            series_matching(&all.series, "KXGOLD15M")[0].ticker,
            "KXGOLD15M"
        );
        assert_eq!(
            series_matching(&all.series, "gold daily")[0].ticker,
            "KXGOLDD"
        );
        assert!(series_matching(&all.series, "gold silver").is_empty());
        assert!(series_matching(&all.series, "  ").is_empty());
    }

    #[test]
    fn each_way_of_asking_reaches_an_open_fifteen_minute_market() {
        let (d, _fake, c) = finder();
        let all = all_series(d.path(), &c).unwrap();
        for q in ["gold", "btc 15", "bitcoin 15 min", "KXGOLD15M", "eth"] {
            let s = &series_matching(&all.series, q)[0];
            assert_eq!(s.frequency, "fifteen_min", "{q}");
            let (events, _) = series_events(&c, &s.ticker, "").unwrap();
            let m = &events[0].markets[0];
            assert!(m.open() && m.ticker.starts_with(&s.ticker), "{q}: {m:?}");
        }
    }

    #[test]
    fn a_category_with_null_tags_reads_and_one_too_big_is_read_by_its_tags() {
        let (_d, fake, c) = finder();
        let cats = categories(&c).unwrap().value;
        let ai = cats.iter().find(|k| k.name == "AI").unwrap();
        assert!(ai.tags.is_empty());
        assert_eq!(
            cats.iter().map(|k| k.name.as_str()).collect::<Vec<_>>(),
            ["AI", "Commodities", "Crypto", "Sports"]
        );
        let l = series_of(&c, "AI").unwrap().value;
        assert_eq!((tickers(&l.series), l.by_tags), (vec!["KXAIMODEL"], false));
        fake.state.lock().unwrap().series_most = Some(3);
        let l = series_of(&c, "Crypto").unwrap().value;
        assert!(l.by_tags);
        let mut got = tickers(&l.series);
        got.sort();
        assert_eq!(
            got,
            [
                "KXBTC15M",
                "KXBTCD",
                "KXBTCMAX150",
                "KXETH15M",
                "KXETHD",
                "KXSOLMON"
            ]
        );
        assert_eq!(reads(&fake, "/series?category=Crypto&tags="), 5);
        assert_eq!(reads(&fake, "/series?category=Crypto&include_volume"), 1);
        assert_eq!((l.untagged, l.skipped.is_empty()), (Some(1), true));
        assert_eq!(
            l.edge_words("Crypto").as_deref(),
            Some("1 series in Crypto has no tag, so it cannot be listed.")
        );
        assert_eq!(reads(&fake, "/series?category=Crypto"), 7);
        assert!(
            series_of(&c, "Nope")
                .unwrap_err()
                .contains("no category Nope")
        );
    }

    #[test]
    fn a_tag_whose_answer_is_too_big_even_alone_fails_only_itself_and_is_said() {
        let (_d, fake, c) = finder();
        fake.state.lock().unwrap().series_most = Some(1);
        let l = series_of(&c, "Crypto").unwrap().value;
        assert!(l.by_tags && !l.skipped.is_empty(), "{l:?}");
        assert_eq!(l.untagged, Some(1));
        let words = l.edge_words("Crypto").unwrap();
        assert!(
            words.starts_with(
                "1 series in Crypto has no tag, so it cannot be listed; Kalshi's answer for tag"
            ) && words.contains("is too big to read, so"),
            "{words}"
        );
        for t in &l.skipped {
            assert!(words.contains(t.as_str()), "{t}: {words}");
        }
        assert!(
            l.series
                .iter()
                .all(|s| s.tags.iter().any(|t| !l.skipped.contains(t))),
            "{l:?}"
        );
    }

    #[test]
    fn a_list_is_kept_an_hour_and_read_once_for_two_at_the_same_time() {
        let (d, fake, c) = finder();
        series_of(&c, "Commodities").unwrap();
        series_of(&c, "Commodities").unwrap();
        assert_eq!(reads(&fake, "/series?category=Commodities"), 1);
        assert_eq!(reads(&fake, "/search/tags_by_categories"), 1);
        fake.state.lock().unwrap().delay_ms = 200;
        std::thread::scope(|s| {
            for _ in 0..3 {
                s.spawn(|| {
                    let c = Client::open(d.path(), Site::Demo).unwrap();
                    series_of(&c, "Sports").unwrap();
                });
            }
        });
        assert_eq!(reads(&fake, "/series?category=Sports"), 1);
        all_series(d.path(), &c).unwrap();
        assert_eq!(reads(&fake, "/series?category=Commodities"), 1);
        assert_eq!(reads(&fake, "/series?category=AI"), 1);
    }

    #[test]
    fn a_renewal_reads_every_list_again_and_a_search_after_it_reads_nothing() {
        let (d, fake, c) = finder();
        all_series(d.path(), &c).unwrap();
        let before = reads(&fake, "/series?category=");
        assert_eq!(reads(&fake, "/series?category=AI"), 1);
        assert_eq!(renew_series(&c).unwrap(), 0);
        assert_eq!(reads(&fake, "/search/tags_by_categories"), 2);
        assert_eq!(reads(&fake, "/series?category=AI"), 2);
        assert_eq!(reads(&fake, "/series?category=Sports"), 2);
        let renewed = reads(&fake, "/series?category=");
        assert!(renewed > before, "{before} {renewed}");
        all_series(d.path(), &c).unwrap();
        assert_eq!(reads(&fake, "/series?category="), renewed);
        fake.state.lock().unwrap().series_500 = true;
        assert_eq!(renew_series(&c).unwrap(), 4);
        let all = all_series(d.path(), &c).unwrap();
        assert!(all.missed.is_empty() && !all.series.is_empty());
    }

    #[test]
    fn a_series_read_that_fails_is_said_and_never_kept() {
        let (d, fake, c) = finder();
        fake.state.lock().unwrap().series_500 = true;
        let all = all_series(d.path(), &c).unwrap();
        assert!(all.series.is_empty());
        assert_eq!(all.missed.len(), 4, "{:?}", all.missed);
        assert!(all.missed[0].1.contains("500"), "{:?}", all.missed);
        assert_eq!(reads(&fake, "/series?category=Crypto&tags="), 0);
        fake.state.lock().unwrap().series_500 = false;
        assert_eq!(series_of(&c, "Crypto").unwrap().value.series.len(), 7);
    }

    #[test]
    fn a_series_open_events_come_soonest_first_with_their_open_markets() {
        let (_d, _fake, c) = finder();
        let (events, cursor) = series_events(&c, "KXBTCD", "").unwrap();
        assert_eq!(cursor, "");
        assert_eq!(
            events
                .iter()
                .map(|e| e.event_ticker.as_str())
                .collect::<Vec<_>>(),
            ["KXBTCD-26NOV2921", "KXBTCD-26NOV2922"]
        );
        assert_eq!(events[0].markets.len(), 3);
        assert_eq!(events[0].sub_title, "On Nov 29, 2026 at 9pm EST");
        assert!(series_events(&c, "KXGOLDD", "").unwrap().0.is_empty());
        assert!(series_events(&c, "../x", "").is_err());
        assert!(series_events(&c, "KXBTCD", "a b").is_err());
        assert_eq!(one_series(&c, "KXGOLDD").unwrap().frequency, "daily");
    }

    #[test]
    fn the_word_search_says_what_it_looked_at() {
        assert_eq!(
            looked_words(5000),
            "Looked at the 5,000 newest of Kalshi's open markets; any older one is not looked at."
        );
        assert_eq!(
            looked_words(12),
            "Looked at all 12 of Kalshi's open markets."
        );
        assert_eq!(thousands(1234567), "1,234,567");
        assert_eq!(enc("Oil & Gas,15 min"), "Oil%20%26%20Gas%2C15%20min");
        assert_eq!(every("fifteen_min"), "15 min");
        assert_eq!(every("one_off"), "one-off");
    }

    #[test]
    fn more_than_thirty_markets_list_the_most_traded_in_kalshis_order() {
        let (_d, fake, c) = finder();
        {
            let mut s = fake.state.lock().unwrap();
            for i in 0..40 {
                let t = format!("KXBTCD-26NOV2922-T{i:02}");
                s.markets.insert(
                    t.clone(),
                    json!({"ticker": t, "event_ticker": "KXBTCD-26NOV2922", "status": "active",
                        "volume_fp": format!("{}.00", if i % 2 == 0 { 0 } else { i }), "close_time": "2099-01-01T00:00:00Z"}),
                );
            }
        }
        let (events, _) = series_events(&c, "KXBTCD", "").unwrap();
        let e = &events[1];
        assert_eq!((e.markets.len(), e.more), (EVENT_MARKETS, 11));
        assert!(e.markets.iter().any(|m| m.ticker.ends_with("T39")));
        let pos: Vec<usize> = e
            .markets
            .iter()
            .filter_map(|m| m.ticker.rsplit('T').next()?.parse().ok())
            .collect();
        assert!(pos.windows(2).all(|w| w[0] < w[1]), "{pos:?}");
    }

    #[test]
    fn zero_volume_ties_center_around_active_strikes_in_ascending_order() {
        let (_d, fake, c) = finder();
        {
            let mut s = fake.state.lock().unwrap();
            for i in 0..60 {
                let t = format!("KXBTCD-26NOV2922-T{i:02}");
                let vol = if (44..=46).contains(&i) { 50.0 } else { 0.0 };
                s.markets.insert(
                    t.clone(),
                    json!({"ticker": t, "event_ticker": "KXBTCD-26NOV2922", "status": "active",
                        "volume_fp": format!("{vol:.2}"), "close_time": "2099-01-01T00:00:00Z"}),
                );
            }
        }
        let (events, _) = series_events(&c, "KXBTCD", "").unwrap();
        let e = &events[1];
        assert_eq!((e.markets.len(), e.more), (EVENT_MARKETS, 31));
        let pos: Vec<usize> = e
            .markets
            .iter()
            .filter_map(|m| m.ticker.rsplit('T').next()?.parse().ok())
            .collect();
        assert!(
            pos.contains(&44) && pos.contains(&45) && pos.contains(&46),
            "{pos:?}"
        );
        assert!(
            !pos.contains(&0),
            "deep-ITM dead strike 0 should not crowd out ATM: {pos:?}"
        );
        assert!(pos.windows(2).all(|w| w[0] < w[1]), "{pos:?}");
    }
}
