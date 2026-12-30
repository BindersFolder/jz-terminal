//! Moomoo's Web API, market data only: one signed REST client and the quote socket; the
//! gateway program's live price levels; and Moomoo's news search, read with no key.

#[cfg(test)]
mod client_tests;
#[cfg(any(test, feature = "fake"))]
pub mod fake;
pub mod feed;
pub mod gateway;
pub mod news;
pub mod pace;
pub mod shapes;
pub mod sign;

#[cfg(all(feature = "fake", not(debug_assertions)))]
compile_error!(
    "the fake feature is for tests: a release build reaches Moomoo only through the network"
);

use std::sync::{Arc, OnceLock};
use std::time::Duration;

use serde_json::Value;

pub use pace::Pace;
pub use sign::{Keys, default_dir, folder_owner_only, key_present, signed_headers};

const PREFIX: &str = "/api/v1.0/quote";
const TIMEOUT: Duration = Duration::from_secs(15);
const MOST_BYTES: u64 = 8_000_000;

#[cfg(not(any(test, feature = "fake")))]
pub(crate) fn rest_base() -> &'static str {
    "https://webapi.moomoo.com"
}

#[cfg(any(test, feature = "fake"))]
pub(crate) fn rest_base() -> &'static str {
    "http://127.0.0.1:9"
}

#[cfg(not(any(test, feature = "fake")))]
pub(crate) fn ws_url() -> &'static str {
    "wss://webapi-quote.moomoo.com/ws"
}

#[cfg(any(test, feature = "fake"))]
pub(crate) fn ws_url() -> &'static str {
    "ws://127.0.0.1:9/ws"
}

/// Every request this crate can make: market-data reads, nothing else.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Call {
    Permissions,
    StockQuote,
    OrderBook,
    RtTicker,
    HistoryKline,
    SubQuota,
    HistoryQuota,
}

impl Call {
    pub const ALL: [Call; 7] = [
        Call::Permissions,
        Call::StockQuote,
        Call::OrderBook,
        Call::RtTicker,
        Call::HistoryKline,
        Call::SubQuota,
        Call::HistoryQuota,
    ];

    pub fn method(self) -> &'static str {
        match self {
            Call::StockQuote | Call::OrderBook => "POST",
            _ => "GET",
        }
    }

    /// The path after /api/v1.0/quote; `{symbol}` stands for one symbol.
    pub fn tail(self) -> &'static str {
        match self {
            Call::Permissions => "/permissions",
            Call::StockQuote => "/stock-quote",
            Call::OrderBook => "/order-book",
            Call::RtTicker => "/{symbol}/rt-ticker",
            Call::HistoryKline => "/{symbol}/history-kline",
            Call::SubQuota => "/quotas/subscription",
            Call::HistoryQuota => "/quotas/history-kline",
        }
    }

    fn query_names(self) -> &'static [&'static str] {
        match self {
            Call::RtTicker => &["num"],
            Call::HistoryKline => &[
                "end",
                "ktype",
                "autype",
                "num",
                "extended_time",
                "next_time",
                "page_token",
            ],
            Call::HistoryQuota => &["pool", "offset", "limit"],
            _ => &[],
        }
    }
}

/// A Moomoo symbol of a US stock or fund: `US.` and the ticker.
pub fn us_symbol(ticker: &str) -> Option<String> {
    let t = ticker.trim().to_ascii_uppercase();
    let ok = (1..=10).contains(&t.len())
        && t.as_bytes()[0].is_ascii_alphabetic()
        && t.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
        && !t.contains("..");
    ok.then(|| format!("US.{t}"))
}

fn plain_value(v: &str) -> bool {
    (1..=64).contains(&v.len())
        && v.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b))
}

/// The wall every request passes before it is signed: a market-data path of this crate's own,
/// its own method, and only that call's plain query names.
pub fn gate(method: &str, path: &str, query: &str) -> Result<Call, String> {
    let Some(tail) = path.strip_prefix(PREFIX) else {
        return Err("not a Moomoo quote path".into());
    };
    let call = Call::ALL
        .into_iter()
        .find(|c| match c.tail().split_once("{symbol}") {
            None => c.tail() == tail,
            Some((pre, post)) => tail
                .strip_prefix(pre)
                .and_then(|r| r.strip_suffix(post))
                .and_then(|sym| sym.strip_prefix("US."))
                .is_some_and(|t| us_symbol(t).is_some_and(|s| s.len() == t.len() + 3)),
        })
        .ok_or("not a path this crate asks")?;
    if call.method() != method {
        return Err(format!("{method} {path} is not a call this crate makes"));
    }
    if !query.is_empty() {
        for kv in query.split('&') {
            let Some((k, v)) = kv.split_once('=') else {
                return Err("not a plain query".into());
            };
            if !call.query_names().contains(&k) || !plain_value(v) {
                return Err("not this call's query".into());
            }
        }
    }
    Ok(call)
}

pub struct Req {
    pub call: Call,
    pub path: String,
    pub query: String,
    pub body: Option<String>,
}

impl Req {
    pub fn url(&self) -> String {
        if self.query.is_empty() {
            format!("{}{}", rest_base(), self.path)
        } else {
            format!("{}{}?{}", rest_base(), self.path, self.query)
        }
    }
}

impl std::fmt::Debug for Req {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Req({} {})", self.call.method(), self.url())
    }
}

pub struct Resp {
    pub status: u16,
    pub retry_after: Option<u64>,
    pub body: String,
}

pub trait Transport: Send + Sync {
    fn call(
        &self,
        req: &Req,
        headers: &[(&'static str, zeroize::Zeroizing<String>)],
    ) -> Result<Resp, String>;
}

struct Net;

fn agent() -> &'static ureq::Agent {
    static A: OnceLock<ureq::Agent> = OnceLock::new();
    A.get_or_init(|| {
        ureq::AgentBuilder::new()
            .timeout(TIMEOUT)
            .redirects(0)
            .build()
    })
}

fn read_resp(r: ureq::Response) -> Result<Resp, String> {
    use std::io::Read as _;
    let status = r.status();
    let retry_after = r.header("Retry-After").and_then(|v| v.trim().parse().ok());
    let mut buf = Vec::new();
    r.into_reader()
        .take(MOST_BYTES + 1)
        .read_to_end(&mut buf)
        .map_err(|e| format!("Moomoo's answer could not be read ({:?})", e.kind()))?;
    if buf.len() as u64 > MOST_BYTES {
        return Err("Moomoo's answer was larger than it should be".into());
    }
    Ok(Resp {
        status,
        retry_after,
        body: String::from_utf8_lossy(&buf).to_string(),
    })
}

impl Transport for Net {
    fn call(
        &self,
        req: &Req,
        headers: &[(&'static str, zeroize::Zeroizing<String>)],
    ) -> Result<Resp, String> {
        let mut r = agent().request(req.call.method(), &req.url());
        for (k, v) in headers {
            r = r.set(k, v);
        }
        let got = match &req.body {
            Some(b) => r.set("Content-Type", "application/json").send_string(b),
            None => r.call(),
        };
        match got {
            Ok(resp) | Err(ureq::Error::Status(_, resp)) => read_resp(resp),
            Err(ureq::Error::Transport(t)) => {
                Err(format!("Moomoo could not be reached ({})", t.kind()))
            }
        }
    }
}

/// What a failed read was, so a caller can say it plainly.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fail {
    /// Not asked: the pace or a back-off held it.
    Held(String),
    /// Moomoo said a quota is used up.
    Quota(String),
    /// Anything else, in plain words.
    Said(String),
}

impl Fail {
    pub fn words(&self) -> &str {
        match self {
            Fail::Held(w) | Fail::Quota(w) | Fail::Said(w) => w,
        }
    }
}

impl std::fmt::Display for Fail {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.words())
    }
}

pub type Got<T> = std::result::Result<T, Fail>;

/// One answer opened: its `data`, and the whole body for `pagination` and `skipped`.
pub struct Opened {
    pub data: Value,
    pub whole: Value,
}

fn clip(s: &str) -> String {
    let s: String = s.chars().filter(|c| !c.is_control()).take(160).collect();
    s.trim().to_string()
}

/// Reads Moomoo's envelope (`ret_code`, or the newer `code`), telling the pace what it heard.
pub(crate) fn open(resp: &Resp, pace: &Pace, keys: &Keys) -> Got<Opened> {
    let v: Option<Value> = serde_json::from_str(&resp.body).ok();
    let code = v.as_ref().and_then(|v| {
        v.get("ret_code")
            .or_else(|| v.get("code"))
            .and_then(Value::as_i64)
    });
    let said = v
        .as_ref()
        .map(|v| {
            let e = v["error"]["message"]
                .as_str()
                .or_else(|| v["ret_msg"].as_str())
                .or_else(|| v["message"].as_str())
                .unwrap_or("");
            keys.scrub(&clip(e))
        })
        .unwrap_or_default();
    let ecode = v
        .as_ref()
        .and_then(|v| v["error"]["code"].as_str().map(|c| keys.scrub(&clip(c))))
        .unwrap_or_default();
    if resp.status == 429 || code == Some(-12011) {
        pace.cool_for(Duration::from_secs(pace::BLOCKED_COOL_S));
        return Err(Fail::Held(format!(
            "Moomoo said too many requests from this address: nothing is asked for {} seconds",
            pace::BLOCKED_COOL_S
        )));
    }
    if resp.status == 401 || code == Some(-12006) || code == Some(-12102) {
        return Err(Fail::Said(
            "Moomoo refused the key (a wrong or disabled AppKey, or this machine's clock is more than 5 seconds off)".into(),
        ));
    }
    match code {
        Some(0) if resp.status < 300 => Ok(Opened {
            data: v.as_ref().map(|v| v["data"].clone()).unwrap_or(Value::Null),
            whole: v.unwrap_or(Value::Null),
        }),
        Some(-11) => {
            let s = resp
                .retry_after
                .unwrap_or(if ecode == "history_quota_busy" { 1 } else { 2 })
                .max(1);
            pace.cool_for(Duration::from_secs(s));
            Err(Fail::Held(format!(
                "Moomoo asked to wait {s} second{} ({}); nothing more was asked",
                if s == 1 { "" } else { "s" },
                if ecode.is_empty() {
                    "rate_limited".to_string()
                } else {
                    ecode
                }
            )))
        }
        Some(-12) => Err(Fail::Quota(if ecode == "sub_quota_exceeded" {
            "Moomoo's subscription quota is full".into()
        } else {
            "Moomoo's history quota is used up: no new symbol's bars until a slot frees (each is held 7 days)".into()
        })),
        Some(-13) => {
            pace.cool_for(Duration::from_secs(pace::UNAVAILABLE_COOL_S));
            Err(Fail::Held(format!(
                "Moomoo's quota service is down for now: nothing is asked for {} seconds",
                pace::UNAVAILABLE_COOL_S
            )))
        }
        Some(-9) => Err(Fail::Said(format!(
            "Moomoo: no permission for this data ({said})"
        ))),
        Some(-7) => Err(Fail::Said("Moomoo does not know that symbol".into())),
        Some(-8) => Err(Fail::Said(
            "Moomoo does not offer this for that symbol".into(),
        )),
        Some(c) => Err(Fail::Said(format!("Moomoo answered {c}: {said}"))),
        None => Err(Fail::Said(format!(
            "Moomoo answered HTTP {} without its usual reply",
            resp.status
        ))),
    }
}

fn shared_pace() -> Arc<Pace> {
    static P: OnceLock<Arc<Pace>> = OnceLock::new();
    P.get_or_init(|| Arc::new(Pace::new(pace::REST_PER_MINUTE)))
        .clone()
}

/// The REST client. Every client in this process shares one pace, as they share one address.
pub struct Client {
    keys: Arc<Keys>,
    transport: Arc<dyn Transport>,
    pace: Arc<Pace>,
}

impl Client {
    pub fn new(keys: Arc<Keys>) -> Self {
        Self {
            keys,
            transport: Arc::new(Net),
            pace: shared_pace(),
        }
    }

    #[cfg(any(test, feature = "fake"))]
    pub fn with(keys: Arc<Keys>, transport: Arc<dyn Transport>, pace: Arc<Pace>) -> Self {
        Self {
            keys,
            transport,
            pace,
        }
    }

    /// Requests in the last minute and the pace's ceiling, for the screen.
    pub fn used(&self) -> (usize, usize) {
        self.pace.used()
    }

    pub fn shared_used() -> (usize, usize, Option<u64>) {
        let p = shared_pace();
        let (u, c) = p.used();
        (u, c, p.cooling_s())
    }

    fn ask(
        &self,
        call: Call,
        symbol: Option<&str>,
        query: String,
        body: Option<String>,
    ) -> Got<Opened> {
        let path = format!(
            "{PREFIX}{}",
            call.tail().replace("{symbol}", symbol.unwrap_or(""))
        );
        let gated = gate(call.method(), &path, &query).map_err(Fail::Said)?;
        if gated != call {
            return Err(Fail::Said(
                "the request did not pass this crate's wall".into(),
            ));
        }
        self.pace.take().map_err(Fail::Held)?;
        let req = Req {
            call,
            path,
            query,
            body,
        };
        let ts = chrono::Utc::now().timestamp_millis();
        let headers = sign::headers(
            &self.keys,
            ts,
            call.method(),
            &req.path,
            &req.query,
            req.body.as_deref(),
        );
        let resp = self
            .transport
            .call(&req, &headers)
            .map_err(|e| Fail::Said(self.keys.scrub(&e)))?;
        open(&resp, &self.pace, &self.keys)
    }

    pub fn permissions(&self) -> Got<shapes::Permissions> {
        let o = self.ask(Call::Permissions, None, String::new(), None)?;
        Ok(shapes::Permissions::read(&o.data))
    }

    /// Quotes for up to 400 symbols in one request; no subscription slot is used.
    pub fn quotes(&self, tickers: &[String]) -> Got<(Vec<shapes::Quote>, Vec<String>)> {
        let codes: Vec<String> = tickers.iter().filter_map(|t| us_symbol(t)).collect();
        if codes.is_empty() || codes.len() > 400 || codes.len() != tickers.len() {
            return Err(Fail::Said("1 to 400 US symbols".into()));
        }
        let body = serde_json::json!({"code_list": codes}).to_string();
        let o = self.ask(Call::StockQuote, None, String::new(), Some(body))?;
        Ok(shapes::Quote::list(&o.data, &o.whole))
    }

    /// The order book, every venue Moomoo returns, as deep as the account's data allows.
    pub fn book(&self, ticker: &str) -> Got<shapes::Book> {
        let code = us_symbol(ticker).ok_or_else(|| Fail::Said("not a US symbol".into()))?;
        let body = serde_json::json!({"code": code}).to_string();
        let o = self.ask(Call::OrderBook, None, String::new(), Some(body))?;
        Ok(shapes::Book::read(&o.data))
    }

    /// The latest trades, newest first.
    pub fn ticks(&self, ticker: &str, num: u32) -> Got<Vec<shapes::Tick>> {
        let code = us_symbol(ticker).ok_or_else(|| Fail::Said("not a US symbol".into()))?;
        let o = self.ask(
            Call::RtTicker,
            Some(&code),
            format!("num={}", num.clamp(1, 750)),
            None,
        )?;
        Ok(shapes::Tick::list(&o.data))
    }

    /// Up to `want` bars ending before `end` (minute bars stop at 00:00 of that date), walked
    /// back a page at a time, at most `pages` pages. Oldest first.
    pub fn bars(&self, ticker: &str, ask: &shapes::BarAsk) -> Got<Vec<shapes::Bar>> {
        let code = us_symbol(ticker).ok_or_else(|| Fail::Said("not a US symbol".into()))?;
        let num = ask.want.clamp(1, shapes::PAGE_MOST);
        let first = format!(
            "end={}&ktype={}&autype={}&num={num}&extended_time={}",
            ask.end.format("%Y-%m-%d"),
            ask.ktype,
            ask.autype,
            ask.extended
        );
        let mut out: Vec<shapes::Bar> = vec![];
        let mut query = first.clone();
        for _ in 0..ask.pages.max(1) {
            let o = self.ask(Call::HistoryKline, Some(&code), query.clone(), None)?;
            let page = shapes::Bar::list(&o.data);
            let empty = page.is_empty();
            let mut joined = page;
            joined.append(&mut out);
            out = joined;
            if empty || out.len() as u32 >= ask.want {
                break;
            }
            let more = o.whole["pagination"]["has_more"].as_bool().unwrap_or(false);
            let token = o.whole["pagination"]["next_page_token"]
                .as_str()
                .filter(|t| plain_value(t));
            let next = o.data["next_time"].as_i64().filter(|t| *t > 0);
            query = match (more, token, next) {
                (true, Some(t), _) => format!("{first}&page_token={t}"),
                (_, _, Some(n)) => format!(
                    "ktype={}&autype={}&num={num}&extended_time={}&next_time={n}",
                    ask.ktype, ask.autype, ask.extended
                ),
                _ => break,
            };
        }
        out.sort_by_key(|b| b.time_ms);
        out.dedup_by_key(|b| b.time_ms);
        let keep = ask.want as usize;
        if out.len() > keep {
            out.drain(..out.len() - keep);
        }
        Ok(out)
    }

    pub fn sub_quota(&self) -> Got<shapes::SubQuota> {
        let o = self.ask(Call::SubQuota, None, String::new(), None)?;
        Ok(shapes::SubQuota::read(&o.data))
    }

    pub fn history_quota(&self) -> Got<shapes::HistoryQuota> {
        let o = self.ask(
            Call::HistoryQuota,
            None,
            "pool=standard&offset=0&limit=200".into(),
            None,
        )?;
        Ok(shapes::HistoryQuota::read(&o.data))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_wall_lets_through_only_this_crates_own_reads() {
        assert_eq!(
            gate("GET", "/api/v1.0/quote/permissions", ""),
            Ok(Call::Permissions)
        );
        assert_eq!(
            gate("POST", "/api/v1.0/quote/stock-quote", ""),
            Ok(Call::StockQuote)
        );
        assert_eq!(
            gate("POST", "/api/v1.0/quote/order-book", ""),
            Ok(Call::OrderBook)
        );
        assert_eq!(
            gate("GET", "/api/v1.0/quote/US.AAPL/rt-ticker", "num=50"),
            Ok(Call::RtTicker)
        );
        assert_eq!(
            gate(
                "GET",
                "/api/v1.0/quote/US.BRK.B/history-kline",
                "end=2026-12-15&ktype=2&autype=1&num=370&extended_time=0"
            ),
            Ok(Call::HistoryKline)
        );
        assert_eq!(
            gate(
                "GET",
                "/api/v1.0/quote/quotas/history-kline",
                "pool=standard&offset=0&limit=200"
            ),
            Ok(Call::HistoryQuota)
        );
        for (m, p, q) in [
            ("GET", "/api/v1.0/quote/stock-quote", ""),
            ("POST", "/api/v1.0/quote/permissions", ""),
            ("GET", "/api/v1.0/quote/HK.00700/rt-ticker", ""),
            (
                "GET",
                "/api/v1.0/quote/US.AAPL/rt-ticker",
                "num=5&period=AFTER",
            ),
            ("GET", "/api/v1.0/quote/US.AAPL/rt-ticker", "num=5;x"),
            ("GET", "/api/v1.0/quote/US../rt-ticker", ""),
            ("GET", "/api/v1.0/quote/US.AAPL/x/rt-ticker", ""),
            ("GET", "/api/v1.0/server-time", ""),
            ("GET", "/api/v1.0/quote/US.AAPL/cur-kline", ""),
        ] {
            assert!(gate(m, p, q).is_err(), "{m} {p}?{q}");
        }
    }

    #[test]
    fn a_us_symbol_is_us_and_one_ticker() {
        assert_eq!(us_symbol("aapl").as_deref(), Some("US.AAPL"));
        assert_eq!(us_symbol("BRK.B").as_deref(), Some("US.BRK.B"));
        for bad in ["", "1AB", "A/B", "A..B", "ABCDEFGHIJK", "A B"] {
            assert!(us_symbol(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn a_test_build_reaches_no_moomoo_address() {
        assert!(rest_base().starts_with("http://127.0.0.1:9"));
        assert!(ws_url().starts_with("ws://127.0.0.1:9"));
        let src = include_str!("lib.rs");
        let real = src.matches(["moomoo", ".com"].concat().as_str()).count();
        assert_eq!(
            real, 2,
            "the two real hosts, each once, behind cfg(not(test))"
        );
    }
}
