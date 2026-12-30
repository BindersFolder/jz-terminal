use serde_json::{Value, json};
use zeroize::Zeroizing;

use crate::{Call, Client, Mode};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TokenStatus {
    Pending,
    Normal,
    Invalid,
    Expired,
    Other(String),
}

impl TokenStatus {
    fn read(w: &str) -> Self {
        match w {
            "PENDING" => TokenStatus::Pending,
            "NORMAL" => TokenStatus::Normal,
            "INVALID" => TokenStatus::Invalid,
            "EXPIRED" => TokenStatus::Expired,
            o => TokenStatus::Other(
                o.chars()
                    .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
                    .take(24)
                    .collect(),
            ),
        }
    }

    pub fn word(&self) -> &str {
        match self {
            TokenStatus::Pending => "PENDING",
            TokenStatus::Normal => "NORMAL",
            TokenStatus::Invalid => "INVALID",
            TokenStatus::Expired => "EXPIRED",
            TokenStatus::Other(w) => w,
        }
    }
}

pub struct Token {
    value: Zeroizing<String>,
    pub expires_at_ms: i64,
    pub status: TokenStatus,
}

impl Token {
    pub fn value(&self) -> &str {
        &self.value
    }
}

impl std::fmt::Debug for Token {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Token([hidden], {}, {})",
            self.status.word(),
            self.expires_at_ms
        )
    }
}

pub fn token_ok(t: &str) -> bool {
    (16..=128).contains(&t.len()) && t.bytes().all(|b| b.is_ascii_alphanumeric())
}

fn unwrap_data(v: &Value) -> &Value {
    v.get("data").filter(|d| !d.is_null()).unwrap_or(v)
}

fn token_of(v: &Value) -> Result<Token, String> {
    let v = unwrap_data(v);
    let value = v
        .get("token")
        .and_then(Value::as_str)
        .filter(|t| token_ok(t))
        .ok_or_else(|| "Webull's answer had no token of the documented shape".to_string())?;
    let expires_at_ms =
        int(v.get("expires_at")).ok_or_else(|| "Webull's answer had no expires_at".to_string())?;
    let status = v
        .get("status")
        .and_then(Value::as_str)
        .map(TokenStatus::read)
        .ok_or_else(|| "Webull's answer had no token status".to_string())?;
    Ok(Token {
        value: Zeroizing::new(value.to_string()),
        expires_at_ms,
        status,
    })
}

fn num(v: Option<&Value>) -> Option<f64> {
    match v? {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
    .filter(|x: &f64| x.is_finite())
}

fn int(v: Option<&Value>) -> Option<i64> {
    match v? {
        Value::Number(n) => n.as_i64(),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

fn text(v: Option<&Value>) -> Option<String> {
    v.and_then(Value::as_str)
        .map(|s| s.chars().filter(|c| !c.is_control()).take(80).collect())
}

fn time_ms(v: Option<&Value>) -> Option<i64> {
    if let Some(n) = int(v) {
        return Some(n);
    }
    let s = v?.as_str()?;
    chrono::DateTime::parse_from_str(s, "%Y-%m-%dT%H:%M:%S%.f%z")
        .or_else(|_| chrono::DateTime::parse_from_rfc3339(s))
        .ok()
        .map(|t| t.timestamp_millis())
}

fn list(v: &Value) -> Vec<&Value> {
    let v = unwrap_data(v);
    match v {
        Value::Array(a) => a.iter().collect(),
        Value::Object(o) => o
            .get("result")
            .or_else(|| o.get("list"))
            .and_then(Value::as_array)
            .map(|a| a.iter().collect())
            .unwrap_or_default(),
        _ => vec![],
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Category {
    UsStock,
    UsEtf,
    UsCrypto,
    UsFutures,
}

impl Category {
    pub fn word(self) -> &'static str {
        match self {
            Category::UsStock => "US_STOCK",
            Category::UsEtf => "US_ETF",
            Category::UsCrypto => "US_CRYPTO",
            Category::UsFutures => "US_FUTURES",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hours {
    Pre,
    Rth,
    Ath,
    Ovn,
}

impl Hours {
    pub const ALL: [Hours; 4] = [Hours::Pre, Hours::Rth, Hours::Ath, Hours::Ovn];
    pub const EXTENDED: [Hours; 3] = [Hours::Pre, Hours::Rth, Hours::Ath];

    pub fn word(self) -> &'static str {
        match self {
            Hours::Pre => "PRE",
            Hours::Rth => "RTH",
            Hours::Ath => "ATH",
            Hours::Ovn => "OVN",
        }
    }
}

pub fn needs_overnight_sub(err: &str) -> bool {
    let up = err.to_ascii_uppercase();
    up.contains("403")
        && (up.contains("NIGHT TRADING")
            || up.contains("OVERNIGHT")
            || (up.contains("MARKET_DATA_NOT_SUBSCRIBED") && up.contains("NIGHT")))
}

fn hours_words(h: &[Hours]) -> String {
    let h = if h.is_empty() { &[Hours::Rth][..] } else { h };
    h.iter().map(|x| x.word()).collect::<Vec<_>>().join(",")
}

pub const TIMESPANS: [&str; 11] = [
    "M1", "M5", "M15", "M30", "M60", "M120", "M240", "D", "W", "M", "Y",
];

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Quote {
    pub symbol: String,
    pub price: Option<f64>,
    /// The last regular close; `pre_close` is the one before it.
    pub close: Option<f64>,
    pub pre_close: Option<f64>,
    pub open: Option<f64>,
    pub high: Option<f64>,
    pub low: Option<f64>,
    pub volume: Option<f64>,
    pub change_ratio: Option<f64>,
    pub bid: Option<f64>,
    pub ask: Option<f64>,
    pub bid_size: Option<f64>,
    pub ask_size: Option<f64>,
    pub last_trade_ms: Option<i64>,
    pub quote_time_ms: Option<i64>,
    pub ext_price: Option<f64>,
    pub ext_trade_ms: Option<i64>,
    /// Before the open or after the close; `volume` leaves out what trades after the close.
    pub ext_volume: Option<f64>,
    pub ovn_price: Option<f64>,
    pub ovn_bid: Option<f64>,
    pub ovn_ask: Option<f64>,
    pub ovn_trade_ms: Option<i64>,
    pub open_interest: Option<f64>,
}

fn quote_of(v: &Value) -> Option<Quote> {
    let symbol = text(v.get("symbol")).filter(|s| !s.is_empty())?;
    let n = |k: &str| num(v.get(k));
    Some(Quote {
        symbol,
        price: n("price"),
        close: n("close"),
        pre_close: n("pre_close"),
        open: n("open"),
        high: n("high"),
        low: n("low"),
        volume: n("volume"),
        change_ratio: n("change_ratio"),
        bid: n("bid"),
        ask: n("ask"),
        bid_size: n("bid_size"),
        ask_size: n("ask_size"),
        last_trade_ms: int(v.get("last_trade_time")),
        quote_time_ms: int(v.get("quote_time")),
        ext_price: n("extend_hour_last_price"),
        ext_trade_ms: int(v.get("extend_hour_last_trade_time")),
        ext_volume: n("extend_hour_volume"),
        ovn_price: n("ovn_price"),
        ovn_bid: n("ovn_bid"),
        ovn_ask: n("ovn_ask"),
        ovn_trade_ms: int(v.get("ovn_last_trade_time")),
        open_interest: n("open_interest"),
    })
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bar {
    pub time_ms: i64,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub volume: Option<f64>,
}

fn bar_of(v: &Value) -> Option<Bar> {
    Some(Bar {
        time_ms: time_ms(v.get("time"))?,
        open: num(v.get("open"))?,
        high: num(v.get("high"))?,
        low: num(v.get("low"))?,
        close: num(v.get("close"))?,
        volume: num(v.get("volume")),
    })
}

fn bars_of(v: &Value, symbol: &str) -> Vec<Bar> {
    let items = list(v);
    let per_symbol = items.iter().any(|x| x.get("result").is_some());
    let mut out: Vec<Bar> = if per_symbol {
        items
            .iter()
            .filter(|x| x.get("symbol").and_then(Value::as_str) == Some(symbol))
            .flat_map(|x| list(x).into_iter().filter_map(bar_of).collect::<Vec<_>>())
            .collect()
    } else {
        items.into_iter().filter_map(bar_of).collect()
    };
    out.sort_by_key(|b| b.time_ms);
    out.dedup_by_key(|b| b.time_ms);
    out
}

#[derive(Debug, Clone, PartialEq)]
pub struct Tick {
    pub time_ms: i64,
    pub price: f64,
    pub volume: Option<f64>,
    pub side: Option<String>,
    pub session: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Ranked {
    pub symbol: String,
    pub name: Option<String>,
    pub price: Option<f64>,
    pub change_ratio: Option<f64>,
    pub volume: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ranking {
    Gainers,
    Losers,
    MostActive,
}

pub const RANK_TYPES: [&str; 9] = [
    "PRE_MARKET",
    "AFTER_MARKET",
    "MIN_3",
    "MIN_5",
    "DAY_1",
    "DAY_5",
    "MONTH_1",
    "MONTH_3",
    "WEEK_52",
];

#[derive(Debug, Clone, PartialEq)]
pub struct ListInfo {
    pub id: String,
    pub name: String,
}

pub const LIST_ADD_MAX: usize = 50;
pub const LIST_NAME_MAX: usize = 40;

fn list_id_ok(s: &str) -> bool {
    (1..=64).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
}

fn list_name_ok(s: &str) -> bool {
    (1..=LIST_NAME_MAX).contains(&s.chars().count()) && !s.chars().any(char::is_control)
}

fn list_id(v: &Value) -> Option<String> {
    ["watchlist_id", "watchlistId", "id"]
        .iter()
        .find_map(|k| match v.get(*k)? {
            Value::String(s) => Some(s.clone()),
            Value::Number(n) => Some(n.to_string()),
            _ => None,
        })
        .filter(|s| list_id_ok(s))
}

fn symbol_ok(s: &str) -> bool {
    (1..=24).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

fn symbols_ok(list: &[&str], most: usize) -> Result<String, String> {
    if list.is_empty() || list.len() > most {
        return Err(format!("1 to {most} symbols; not asked"));
    }
    if !list.iter().all(|s| symbol_ok(s)) {
        return Err("not a symbol; not asked".into());
    }
    Ok(list.join(","))
}

impl Client {
    fn live_only(&self) -> Result<(), String> {
        if self.mode != Mode::Live {
            return Err("only a live client asks this; not asked".into());
        }
        Ok(())
    }

    fn data(
        &self,
        call: Call,
        query: &[(&str, &str)],
        body: Option<String>,
    ) -> Result<Value, String> {
        self.live_only()?;
        if !self.keys.has_token() {
            return Err("no Webull access token: request access on Setup; not asked".into());
        }
        self.ask(call, query, body)?
            .ok_or_else(|| format!("Webull answered 404 to {}", call.path()))
    }

    pub fn create_token(&self) -> Result<Token, String> {
        self.live_only()?;
        let v = self
            .ask(Call::TokenCreate, &[], None)?
            .ok_or_else(|| "Webull answered 404 to the token request".to_string())?;
        token_of(&v)
    }

    pub fn check_token(&self, token: &str) -> Result<Token, String> {
        self.live_only()?;
        if !token_ok(token) {
            return Err("not a token of the documented shape; not asked".into());
        }
        let hide = |e: String| e.replace(token, "[token]");
        let body = json!({ "token": token }).to_string();
        let v = self
            .ask(Call::TokenCheck, &[], Some(body))
            .map_err(hide)?
            .ok_or_else(|| "Webull answered 404 to the token check".to_string())?;
        token_of(&v).map_err(hide)
    }

    pub fn stock_snapshots(
        &self,
        symbols: &[&str],
        category: Category,
    ) -> Result<Vec<Quote>, String> {
        self.stock_snapshots_with_overnight(symbols, category, true)
    }

    pub fn stock_snapshots_with_overnight(
        &self,
        symbols: &[&str],
        category: Category,
        overnight: bool,
    ) -> Result<Vec<Quote>, String> {
        let s = symbols_ok(symbols, 100)?;
        let ovn = if overnight { "true" } else { "false" };
        let v = self.data(
            Call::StockSnapshots,
            &[
                ("symbols", &s),
                ("category", category.word()),
                ("extend_hour_required", "true"),
                ("overnight_required", ovn),
            ],
            None,
        )?;
        Ok(list(&v).into_iter().filter_map(quote_of).collect())
    }

    pub fn stock_bars(
        &self,
        symbol: &str,
        category: Category,
        timespan: &str,
        count: u32,
        hours: &[Hours],
    ) -> Result<Vec<Bar>, String> {
        symbols_ok(&[symbol], 1)?;
        if !TIMESPANS.contains(&timespan) {
            return Err("not a bar size Webull names; not asked".into());
        }
        let most = if timespan == "M1" { 1650 } else { 1200 };
        let body = json!({
            "symbols": [symbol],
            "category": category.word(),
            "timespan": timespan,
            "count": count.clamp(1, most),
            "real_time_required": true,
            "trading_sessions": hours_words(hours),
        })
        .to_string();
        let v = self.data(Call::StockBars, &[], Some(body))?;
        Ok(bars_of(&v, symbol))
    }

    pub fn stock_ticks(
        &self,
        symbol: &str,
        count: u32,
        hours: &[Hours],
    ) -> Result<Vec<Tick>, String> {
        symbols_ok(&[symbol], 1)?;
        let n = count.clamp(1, 1000).to_string();
        let h = hours_words(hours);
        let v = self.data(
            Call::StockTicks,
            &[
                ("symbol", symbol),
                ("category", Category::UsStock.word()),
                ("count", &n),
                ("trading_sessions", &h),
            ],
            None,
        )?;
        Ok(list(&v)
            .into_iter()
            .filter_map(|t| {
                Some(Tick {
                    time_ms: time_ms(t.get("time"))?,
                    price: num(t.get("price"))?,
                    volume: num(t.get("volume")),
                    side: text(t.get("side")),
                    session: text(t.get("trading_session")),
                })
            })
            .collect())
    }

    pub fn ranking(&self, which: Ranking, rank_type: &str) -> Result<Vec<Ranked>, String> {
        if !RANK_TYPES.contains(&rank_type) {
            return Err("not a ranking period Webull names; not asked".into());
        }
        let (sort_by, direction) = match which {
            Ranking::Gainers => ("CHANGE_RATIO", "DESC"),
            Ranking::Losers => ("CHANGE_RATIO", "ASC"),
            Ranking::MostActive => ("VOLUME", "DESC"),
        };
        let v = self.data(
            Call::GainersLosers,
            &[
                ("rank_type", rank_type),
                ("category", Category::UsStock.word()),
                ("sort_by", sort_by),
                ("direction", direction),
            ],
            None,
        )?;
        Ok(list(&v)
            .into_iter()
            .filter_map(|r| {
                Some(Ranked {
                    symbol: text(r.get("symbol")).filter(|s| symbol_ok(s))?,
                    name: text(r.get("name")),
                    price: num(r.get("price")),
                    change_ratio: num(r.get("change_ratio")),
                    volume: num(r.get("volume")),
                })
            })
            .collect())
    }

    pub fn wl_lists(&self) -> Result<Vec<ListInfo>, String> {
        let v = self.data(Call::Watchlists, &[], None)?;
        Ok(list(&v)
            .into_iter()
            .filter_map(|l| {
                Some(ListInfo {
                    id: list_id(l)?,
                    name: text(l.get("name"))?,
                })
            })
            .collect())
    }

    /// The new list's id, or none when Webull's answer did not name one.
    pub fn wl_create(&self, name: &str) -> Result<Option<String>, String> {
        if !list_name_ok(name) {
            return Err("not a list name; not asked".into());
        }
        let body = json!({ "name": name }).to_string();
        let v = self.data(Call::WatchlistCreate, &[], Some(body))?;
        Ok(list_id(unwrap_data(&v)))
    }

    pub fn wl_add(&self, id: &str, symbols: &[&str]) -> Result<(), String> {
        if !list_id_ok(id) {
            return Err("not a list id; not asked".into());
        }
        symbols_ok(symbols, LIST_ADD_MAX)?;
        let instruments: Vec<Value> = symbols
            .iter()
            .map(|s| json!({"symbol": s, "category": Category::UsStock.word()}))
            .collect();
        let body = json!({ "watchlist_id": id, "instruments": instruments }).to_string();
        self.data(Call::WatchlistAdd, &[], Some(body)).map(|_| ())
    }

    pub fn wl_delete(&self, id: &str) -> Result<(), String> {
        if !list_id_ok(id) {
            return Err("not a list id; not asked".into());
        }
        let body = json!({ "watchlist_id": id }).to_string();
        self.data(Call::WatchlistDelete, &[], Some(body))
            .map(|_| ())
    }

    pub fn other_snapshots(
        &self,
        symbols: &[&str],
        category: Category,
    ) -> Result<Vec<Quote>, String> {
        let call = match category {
            Category::UsCrypto => Call::CryptoSnapshots,
            Category::UsFutures => Call::FuturesSnapshots,
            _ => return Err("stocks go through stock_snapshots; not asked".into()),
        };
        let s = symbols_ok(symbols, 20)?;
        let v = self.data(
            call,
            &[("symbols", &s), ("category", category.word())],
            None,
        )?;
        Ok(list(&v).into_iter().filter_map(quote_of).collect())
    }

    pub fn other_bars(
        &self,
        symbol: &str,
        category: Category,
        timespan: &str,
        count: u32,
    ) -> Result<Vec<Bar>, String> {
        let call = match category {
            Category::UsCrypto => Call::CryptoBars,
            Category::UsFutures => Call::FuturesBars,
            _ => return Err("stocks go through stock_bars; not asked".into()),
        };
        symbols_ok(&[symbol], 1)?;
        if !TIMESPANS.contains(&timespan) {
            return Err("not a bar size Webull names; not asked".into());
        }
        let n = count.clamp(1, 1200).to_string();
        let v = self.data(
            call,
            &[
                ("symbols", symbol),
                ("category", category.word()),
                ("timespan", timespan),
                ("count", &n),
            ],
            None,
        )?;
        Ok(bars_of(&v, symbol))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::testing::{Canned, KEY, SECRET};
    use crate::{Fail, Keys};

    const TOKEN: &str = "ccb071f764864b65a1fb48484e940a56";

    fn live(token: bool) -> (Client, Arc<Canned>) {
        let t = Arc::new(Canned::default());
        let mut k = Keys::live(KEY, SECRET).unwrap();
        if token {
            k = k.with_token(TOKEN).unwrap();
        }
        (Client::with_mode(Mode::Live, k, t.clone()), t)
    }

    #[test]
    fn create_token_is_a_signed_post_with_no_body_and_the_value_never_shows() {
        let (c, t) = live(false);
        t.answer(
            Call::TokenCreate,
            200,
            &format!(r#"{{"token":"{TOKEN}","expires_at":1767225600000,"status":"PENDING"}}"#),
        );
        let tok = c.create_token().unwrap();
        assert_eq!(tok.value(), TOKEN);
        assert_eq!(tok.status, TokenStatus::Pending);
        assert_eq!(tok.expires_at_ms, 1_767_225_600_000);
        assert!(!format!("{tok:?}").contains("ccb071"));
        let sent = t.sent.lock().unwrap();
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].method, "POST");
        assert!(sent[0].url.ends_with("/auth/tokens/create"));
        assert!(sent[0].url.starts_with("https://api.webull.com/"));
        assert_eq!(sent[0].body, None);
        drop(sent);
        assert_eq!(*t.bad_signatures.lock().unwrap(), 0);
    }

    #[test]
    fn check_token_sends_it_in_the_body_only_and_errors_lose_it() {
        let (c, t) = live(true);
        t.answer(
            Call::TokenCheck,
            200,
            &format!(r#"{{"token":"{TOKEN}","expires_at":"1767225600000","status":"NORMAL"}}"#),
        );
        assert_eq!(c.check_token(TOKEN).unwrap().status, TokenStatus::Normal);
        let body = t.sent.lock().unwrap()[0].body.clone().unwrap();
        assert_eq!(body, format!(r#"{{"token":"{TOKEN}"}}"#));
        t.answer(
            Call::TokenCheck,
            417,
            &format!(r#"{{"error_code":"VERIFY_FAILURE_EXCEED_LIMIT","message":"bad {TOKEN}"}}"#),
        );
        let e = c.check_token(TOKEN).unwrap_err();
        assert!(
            e.contains("417") && e.contains("VERIFY_FAILURE_EXCEED_LIMIT"),
            "{e}"
        );
        assert!(!e.contains("ccb071"), "{e}");
        assert!(c.check_token("short").is_err());
        assert!(c.check_token("not a token at all!!").is_err());
    }

    #[test]
    fn a_paper_client_asks_no_token_and_no_market_data() {
        let t = Arc::new(Canned::default());
        let c = Client::with(
            Keys::new(KEY, SECRET).unwrap().with_token(TOKEN).unwrap(),
            t.clone(),
        );
        assert!(c.create_token().is_err());
        assert!(c.check_token(TOKEN).is_err());
        assert!(c.stock_snapshots(&["SPY"], Category::UsStock).is_err());
        assert!(
            c.stock_bars("SPY", Category::UsStock, "D", 10, &[])
                .is_err()
        );
        assert!(c.ranking(Ranking::Gainers, "DAY_1").is_err());
        assert_eq!(t.sent.lock().unwrap().len(), 0);
    }

    #[test]
    fn market_data_needs_the_token() {
        let (c, t) = live(false);
        let e = c.stock_snapshots(&["SPY"], Category::UsStock).unwrap_err();
        assert!(e.contains("access token"), "{e}");
        assert_eq!(t.sent.lock().unwrap().len(), 0);
    }

    #[test]
    fn snapshots_read_every_session_s_fields() {
        let (c, t) = live(true);
        t.answer(
            Call::StockSnapshots,
            200,
            r#"[{"symbol":"AAPL","price":"190.5","pre_close":"189","bid":"190.4","ask":"190.6","last_trade_time":1765000000000,"extend_hour_last_price":"191","ovn_price":"192","ovn_bid":"191.9","ovn_ask":"192.1"}]"#,
        );
        let q = c
            .stock_snapshots(&["AAPL", "MSFT"], Category::UsStock)
            .unwrap();
        assert_eq!(q[0].price, Some(190.5));
        assert_eq!(q[0].ovn_ask, Some(192.1));
        assert_eq!(q[0].ext_price, Some(191.0));
        let url = t.sent.lock().unwrap()[0].url.clone();
        assert_eq!(
            url,
            "https://api.webull.com/market-data/stocks/snapshots/list?symbols=AAPL,MSFT&category=US_STOCK&extend_hour_required=true&overnight_required=true"
        );
        assert!(c.stock_snapshots(&["A B"], Category::UsStock).is_err());
        assert!(c.stock_snapshots(&[], Category::UsStock).is_err());
    }

    #[test]
    fn stock_bars_ask_every_session_named_and_read_oldest_first() {
        let (c, t) = live(true);
        t.answer(
            Call::StockBars,
            200,
            r#"{"result":[{"symbol":"AAPL","instrument_id":"1","result":[
                {"time":"2026-12-04T15:01:00.000+0000","open":"2","high":"3","low":"1","close":"2.5","volume":"10"},
                {"time":"2026-12-04T15:00:00.000+0000","open":"1","high":"2","low":"1","close":"2","volume":"5"}]}]}"#,
        );
        let b = c
            .stock_bars("AAPL", Category::UsStock, "M1", 5000, &Hours::ALL)
            .unwrap();
        assert_eq!(b.len(), 2);
        assert!(b[0].time_ms < b[1].time_ms);
        assert_eq!(b[1].close, 2.5);
        let sent = t.sent.lock().unwrap();
        assert_eq!(sent[0].method, "POST");
        let body: Value = serde_json::from_str(sent[0].body.as_deref().unwrap()).unwrap();
        assert_eq!(body["trading_sessions"], "PRE,RTH,ATH,OVN");
        assert_eq!(body["real_time_required"], true);
        assert_eq!(body["count"], 1650);
        drop(sent);
        assert!(
            c.stock_bars("AAPL", Category::UsStock, "H1", 5, &[])
                .is_err()
        );
        assert_eq!(*t.bad_signatures.lock().unwrap(), 0);
    }

    #[test]
    fn rankings_ticks_crypto_and_futures_ask_their_documented_paths() {
        let (c, t) = live(true);
        t.answer(
            Call::GainersLosers,
            200,
            r#"[{"symbol":"NVDA","name":"NVIDIA","price":"140","change_ratio":"0.05","volume":"1000"}]"#,
        );
        t.answer(Call::StockTicks, 200, r#"[{"time":1765000000000,"price":"10","volume":"3","side":"B","trading_session":"OVN"}]"#);
        t.answer(
            Call::CryptoSnapshots,
            200,
            r#"[{"symbol":"BTCUSD","price":"90000","quote_time":5}]"#,
        );
        t.answer(Call::FuturesBars, 200, r#"[{"symbol":"ESZ6","result":[{"time":1,"open":1,"high":1,"low":1,"close":1,"volume":1}]}]"#);
        assert_eq!(
            c.ranking(Ranking::MostActive, "DAY_1").unwrap()[0].symbol,
            "NVDA"
        );
        assert_eq!(
            c.stock_ticks("SPY", 10, &[Hours::Ovn]).unwrap()[0]
                .session
                .as_deref(),
            Some("OVN")
        );
        assert_eq!(
            c.other_snapshots(&["BTCUSD"], Category::UsCrypto).unwrap()[0].quote_time_ms,
            Some(5)
        );
        assert_eq!(
            c.other_bars("ESZ6", Category::UsFutures, "M5", 10)
                .unwrap()
                .len(),
            1
        );
        assert!(c.ranking(Ranking::Gainers, "YEAR").is_err());
        assert!(c.other_snapshots(&["SPY"], Category::UsStock).is_err());
        let urls: Vec<String> = t
            .sent
            .lock()
            .unwrap()
            .iter()
            .map(|s| s.url.clone())
            .collect();
        assert_eq!(
            urls,
            [
                "https://api.webull.com/market-data/screeners/gainers-losers/list?rank_type=DAY_1&category=US_STOCK&sort_by=VOLUME&direction=DESC",
                "https://api.webull.com/market-data/stocks/ticks/list?symbol=SPY&category=US_STOCK&count=10&trading_sessions=OVN",
                "https://api.webull.com/market-data/crypto/snapshots/list?symbols=BTCUSD&category=US_CRYPTO",
                "https://api.webull.com/market-data/futures/bars/list?symbols=ESZ6&category=US_FUTURES&timespan=M5&count=10",
            ]
        );
    }

    #[test]
    fn watchlists_ask_their_documented_paths_and_bodies() {
        let (c, t) = live(true);
        t.answer(
            Call::Watchlists,
            200,
            r#"{"data":[{"watchlist_id":"77","name":"Scanner Dec 11"},{"name":"no id"}]}"#,
        );
        t.answer(Call::WatchlistCreate, 200, r#"{"watchlistId":"88"}"#);
        t.answer(Call::WatchlistAdd, 200, "");
        t.answer(Call::WatchlistDelete, 200, "true");
        let l = c.wl_lists().unwrap();
        assert_eq!(
            l,
            vec![ListInfo {
                id: "77".into(),
                name: "Scanner Dec 11".into()
            }]
        );
        assert_eq!(
            c.wl_create("Scanner Dec 11").unwrap().as_deref(),
            Some("88")
        );
        c.wl_add("88", &["ABCD", "WXYZ"]).unwrap();
        c.wl_delete("88").unwrap();
        assert!(c.wl_add("8 8", &["ABCD"]).is_err());
        assert!(c.wl_add("88", &[]).is_err());
        assert!(c.wl_create("").is_err());
        let sent = t.sent.lock().unwrap();
        assert_eq!(sent.len(), 4, "the refused ones were not asked");
        assert_eq!(
            sent[0].url,
            "https://api.webull.com/market-data/watchlists/list"
        );
        assert_eq!(sent[1].method, "POST");
        let b: Value = serde_json::from_str(sent[1].body.as_deref().unwrap()).unwrap();
        assert_eq!(b, json!({"name": "Scanner Dec 11"}));
        let b: Value = serde_json::from_str(sent[2].body.as_deref().unwrap()).unwrap();
        assert_eq!(
            b,
            json!({"watchlist_id": "88", "instruments": [
                {"symbol": "ABCD", "category": "US_STOCK"},
                {"symbol": "WXYZ", "category": "US_STOCK"}]})
        );
        assert_eq!(
            sent[3].url,
            "https://api.webull.com/market-data/watchlists/delete"
        );
        drop(sent);
        assert_eq!(*t.bad_signatures.lock().unwrap(), 0);
    }

    #[test]
    fn a_volume_or_size_webull_did_not_send_stays_unknown_never_zero() {
        let (c, t) = live(true);
        t.answer(
            Call::StockBars,
            200,
            r#"[{"time":1,"open":"1","high":"2","low":"1","close":"2"},{"time":2,"open":"1","high":"2","low":"1","close":"2","volume":"0"}]"#,
        );
        t.answer(
            Call::StockTicks,
            200,
            r#"[{"time":1765000000000,"price":"10"}]"#,
        );
        t.answer(
            Call::CryptoBars,
            200,
            r#"[{"time":1,"open":1,"high":1,"low":1,"close":1}]"#,
        );
        let b = c
            .stock_bars("AAPL", Category::UsStock, "M1", 5, &Hours::ALL)
            .unwrap();
        assert_eq!(b[0].volume, None);
        assert_eq!(b[1].volume, Some(0.0));
        assert_eq!(c.stock_ticks("SPY", 1, &[]).unwrap()[0].volume, None);
        assert_eq!(
            c.other_bars("BTCUSD", Category::UsCrypto, "D", 1).unwrap()[0].volume,
            None
        );
    }

    #[test]
    fn a_429_on_market_data_cools_the_data_lane() {
        let t = Arc::new(Canned::default());
        let k = Keys::live(KEY, SECRET).unwrap().with_token(TOKEN).unwrap();
        let mut c = Client::with_mode(Mode::Live, k, t.clone());
        c.pace = Arc::new(crate::Pace::new(true));
        t.answer(Call::StockSnapshots, 429, "");
        assert!(c.stock_snapshots(&["SPY"], Category::UsStock).is_err());
        let e = c.stock_snapshots(&["SPY"], Category::UsStock).unwrap_err();
        assert!(e.contains("too many requests"), "{e}");
        assert_eq!(t.sent.lock().unwrap().len(), 1);
        t.fail(Call::StockSnapshots, Fail::Lost("x".into()));
    }

    #[test]
    fn overnight_subscription_detection_and_opt_out_snapshot_param() {
        assert!(needs_overnight_sub(
            "Webull answered 403: MARKET_DATA_NOT_SUBSCRIBED: Insufficient permission, please subscribe to NIGHT TRADING STOCK QUOTES."
        ));
        assert!(!needs_overnight_sub(
            "Webull answered 403: MARKET_DATA_NOT_SUBSCRIBED: please subscribe to NASDAQ BASIC."
        ));
        assert!(!needs_overnight_sub("Webull answered 429: NIGHT TRADING"));

        let (c, t) = live(true);
        t.answer(
            Call::StockSnapshots,
            200,
            r#"[{"symbol":"AAPL","price":"190.5"}]"#,
        );
        let q = c
            .stock_snapshots_with_overnight(&["AAPL"], Category::UsStock, false)
            .unwrap();
        assert_eq!(q[0].price, Some(190.5));
        assert_eq!(
            t.sent.lock().unwrap()[0].url,
            "https://api.webull.com/market-data/stocks/snapshots/list?symbols=AAPL&category=US_STOCK&extend_hour_required=true&overnight_required=false"
        );
    }
}
