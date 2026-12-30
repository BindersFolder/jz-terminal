use serde_json::{Value, json};

/// The most bars one history page holds (Moomoo's own).
pub const PAGE_MOST: u32 = 370;

pub(crate) fn num(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
    .filter(|x: &f64| x.is_finite())
}

fn int(v: &Value) -> Option<i64> {
    match v {
        Value::Number(n) => n.as_i64().or_else(|| n.as_f64().map(|f| f as i64)),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

fn text(v: &Value) -> String {
    v.as_str()
        .unwrap_or("")
        .chars()
        .filter(|c| !c.is_control())
        .take(40)
        .collect()
}

/// `US.AAPL` back to `AAPL`; anything else as it came.
pub fn ticker_of(code: &str) -> String {
    code.strip_prefix("US.").unwrap_or(code).to_string()
}

fn scale(v: Option<f64>, precision: i64) -> Option<f64> {
    v.map(|x| x / 10f64.powi(precision.clamp(0, 12) as i32))
}

#[derive(Debug, Clone, PartialEq)]
pub struct Level {
    pub market: String,
    pub category: String,
    pub level: String,
}

/// The account's data levels and quotas. Moomoo's user id is not kept.
#[derive(Debug, Clone, PartialEq)]
pub struct Permissions {
    pub granted: bool,
    pub sub_limit: u32,
    pub history_limit: u32,
    pub totalview: bool,
    pub arca: bool,
    pub levels: Vec<Level>,
}

impl Permissions {
    pub fn read(d: &Value) -> Self {
        let mut levels = vec![];
        for m in d["markets"].as_array().into_iter().flatten() {
            for i in m["items"].as_array().into_iter().flatten() {
                let level = text(&i["level"]);
                if level.is_empty() || level == "NONE" {
                    continue;
                }
                levels.push(Level {
                    market: text(&m["market"]),
                    category: text(&i["category"]),
                    level,
                });
            }
        }
        Self {
            granted: d["open_api_granted"].as_bool().unwrap_or(false),
            sub_limit: int(&d["quotas"]["sub_limit"])
                .unwrap_or(0)
                .clamp(0, 100_000) as u32,
            history_limit: int(&d["quotas"]["history_kline_limit"])
                .unwrap_or(0)
                .clamp(0, 100_000) as u32,
            totalview: d["us_lv2_books"]["nasdaq_totalview"]
                .as_bool()
                .unwrap_or(false),
            arca: d["us_lv2_books"]["arca"].as_bool().unwrap_or(false),
            levels,
        }
    }

    pub fn to_json(&self) -> Value {
        json!({
            "granted": self.granted,
            "sub_limit": self.sub_limit,
            "history_limit": self.history_limit,
            "totalview": self.totalview,
            "arca": self.arca,
            "levels": self.levels.iter().map(|l| json!({"market": l.market, "category": l.category, "level": l.level})).collect::<Vec<_>>(),
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Session {
    pub price: Option<f64>,
    pub change: Option<f64>,
    pub change_pct: Option<f64>,
}

impl Session {
    fn read(v: &Value) -> Option<Self> {
        let price = num(&v["price"]).filter(|p| *p > 0.0)?;
        Some(Self {
            price: Some(price),
            change: num(&v["change_val"]),
            change_pct: num(&v["change_rate"]),
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Quote {
    pub ticker: String,
    pub last: Option<f64>,
    pub open: Option<f64>,
    pub high: Option<f64>,
    pub low: Option<f64>,
    pub prev_close: Option<f64>,
    pub data_time_ms: Option<i64>,
    pub pre: Option<Session>,
    pub after: Option<Session>,
    pub overnight: Option<Session>,
}

impl Quote {
    /// The quotes of a stock-quote answer, and the tickers Moomoo skipped.
    pub fn list(data: &Value, whole: &Value) -> (Vec<Quote>, Vec<String>) {
        let quotes = data["quote_list"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|q| {
                let code = q["code"].as_str()?;
                Some(Quote {
                    ticker: ticker_of(code),
                    last: num(&q["last_price"]).filter(|p| *p > 0.0),
                    open: num(&q["open_price"]),
                    high: num(&q["high_price"]),
                    low: num(&q["low_price"]),
                    prev_close: num(&q["prev_close_price"]).filter(|p| *p > 0.0),
                    data_time_ms: int(&q["data_time"]).filter(|t| *t > 0),
                    pre: Session::read(&q["pre_market"]),
                    after: Session::read(&q["after_market"]),
                    overnight: Session::read(&q["overnight"]),
                })
            })
            .collect();
        let skipped = whole["skipped"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|s| s["code"].as_str().map(ticker_of))
            .collect();
        (quotes, skipped)
    }

    /// The regular session's change against the previous close.
    pub fn change(&self) -> Option<(f64, f64)> {
        let (l, c) = (self.last?, self.prev_close?);
        Some((l - c, (l - c) / c * 100.0))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct BookLevel {
    pub price: f64,
    pub size: f64,
    pub count: Option<i64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Venue {
    pub exchange: String,
    pub bids: Vec<BookLevel>,
    pub asks: Vec<BookLevel>,
    pub time_ms: Option<i64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Book {
    pub ticker: String,
    pub venues: Vec<Venue>,
}

fn levels(v: &Value, precision: i64) -> Vec<BookLevel> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|l| {
            Some(BookLevel {
                price: num(&l["price"]).filter(|p| *p > 0.0)?,
                size: scale(num(&l["volume"]), precision)?,
                count: int(&l["order_count"]).filter(|n| *n > 0),
            })
        })
        .collect()
}

impl Book {
    pub fn read(data: &Value) -> Self {
        let item = match data {
            Value::Array(a) => a.first().cloned().unwrap_or(Value::Null),
            v => v.clone(),
        };
        let venues = item["books"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|b| {
                let p = int(&b["order_volume_precision"]).unwrap_or(0);
                Venue {
                    exchange: {
                        let e = text(&b["exchange"]);
                        if e.is_empty() { "—".into() } else { e }
                    },
                    bids: levels(&b["bid_list"], p),
                    asks: levels(&b["ask_list"], p),
                    time_ms: int(&b["exchange_data_time_ms"]).filter(|t| *t > 0),
                }
            })
            .collect();
        Book {
            ticker: ticker_of(item["code"].as_str().unwrap_or("")),
            venues,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Tick {
    pub time_ms: i64,
    pub price: f64,
    pub size: f64,
    pub side: String,
    pub session: String,
    pub sequence: Option<i64>,
}

impl Tick {
    pub fn list(data: &Value) -> Vec<Tick> {
        let p = int(&data["volume_precision"]).unwrap_or(0);
        data["ticker_list"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|t| {
                Some(Tick {
                    time_ms: int(&t["time"]).filter(|x| *x > 0)?,
                    price: num(&t["price"]).filter(|x| *x > 0.0)?,
                    size: scale(num(&t["volume"]), p)?,
                    side: text(&t["ticker_direction"]),
                    session: text(&t["period_type"]),
                    sequence: int(&t["sequence"]),
                })
            })
            .collect()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Bar {
    pub time_ms: i64,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub volume: Option<f64>,
    /// The bar's market date, as Moomoo gives it (YYYYMMDD).
    pub date: Option<chrono::NaiveDate>,
}

impl Bar {
    pub fn list(data: &Value) -> Vec<Bar> {
        let p = int(&data["volume_precision"]).unwrap_or(0);
        data["kline_list"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|b| {
                Some(Bar {
                    time_ms: int(&b["time_key"])?,
                    open: num(&b["open"])?,
                    high: num(&b["high"])?,
                    low: num(&b["low"])?,
                    close: num(&b["close"])?,
                    volume: scale(num(&b["volume"]), p),
                    date: int(&b["date"]).and_then(|d| {
                        chrono::NaiveDate::parse_from_str(&d.to_string(), "%Y%m%d").ok()
                    }),
                })
            })
            .collect()
    }
}

/// One history read: Moomoo's bar code, adjustment and sessions, the date it ends before,
/// how many bars and at most how many pages.
#[derive(Debug, Clone, PartialEq)]
pub struct BarAsk {
    pub ktype: u32,
    pub autype: u32,
    pub extended: u32,
    pub end: chrono::NaiveDate,
    pub want: u32,
    pub pages: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SubQuota {
    pub total: i64,
    pub used: i64,
    pub remaining: i64,
}

impl SubQuota {
    pub fn read(d: &Value) -> Self {
        Self {
            total: int(&d["total"]).unwrap_or(0),
            used: int(&d["used"]).unwrap_or(0),
            remaining: int(&d["remaining"]).unwrap_or(0),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct HistoryQuota {
    pub total: i64,
    pub used: i64,
    pub reserved: i64,
    pub available: i64,
    /// When the soonest held slot frees, in Unix seconds.
    pub next_free_s: Option<i64>,
}

impl HistoryQuota {
    pub fn read(d: &Value) -> Self {
        Self {
            total: int(&d["total"]).unwrap_or(0),
            used: int(&d["used"]).unwrap_or(0),
            reserved: int(&d["reserved"]).unwrap_or(0),
            available: int(&d["available"]).unwrap_or(0),
            next_free_s: d["details"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|x| int(&x["expires_at"]))
                .min(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn permissions_keep_the_levels_and_quotas_and_drop_the_user_id() {
        let d = json!({"uid": 10001, "updated_at": 1795408052, "open_api_granted": true,
            "quotas": {"sub_limit": 100, "history_kline_limit": 100},
            "us_lv2_books": {"nasdaq_totalview": true, "arca": true},
            "markets": [{"market": "US", "items": [
                {"key": "us_stock", "category": "stock", "level": "LV3"},
                {"key": "us_index", "category": "index", "level": "NONE"},
                {"key": "us_option", "category": "option", "level": "LV1"}]}]});
        let p = Permissions::read(&d);
        assert!(p.granted && p.totalview && p.arca);
        assert_eq!((p.sub_limit, p.history_limit), (100, 100));
        assert_eq!(p.levels.len(), 2);
        let j = p.to_json().to_string();
        assert!(!j.contains("10001") && !j.contains("uid"), "{j}");
    }

    #[test]
    fn a_quote_reads_its_sessions_and_the_skipped_symbols() {
        let data = json!({"quote_list": [{"code": "US.AAPL", "last_price": 180.0, "prev_close_price": 175.0,
            "data_time": 1710000000000i64, "pre_market": {"price": 181.0, "change_val": 6.0, "change_rate": 3.43},
            "after_market": {"price": 0}, "overnight": {}}]});
        let whole = json!({"skipped": [{"code": "US.ZZZZ", "reason": "invalid_symbol"}]});
        let (q, skipped) = Quote::list(&data, &whole);
        assert_eq!(q[0].ticker, "AAPL");
        assert_eq!(q[0].pre.as_ref().unwrap().price, Some(181.0));
        assert!(q[0].after.is_none() && q[0].overnight.is_none());
        let (c, pct) = q[0].change().unwrap();
        assert!((c - 5.0).abs() < 1e-9 && (pct - 2.857).abs() < 0.01);
        assert_eq!(skipped, vec!["ZZZZ".to_string()]);
    }

    #[test]
    fn a_book_keeps_each_venue_apart_and_scales_its_sizes() {
        let data = json!([{"code": "US.NVDA", "books": [
            {"exchange": "NASDAQ", "order_volume_precision": 0, "bid_list": [{"price": 138.4, "volume": 400, "order_count": 3}], "ask_list": [{"price": 138.42, "volume": 300, "order_count": 0}]},
            {"exchange": "ARCA", "order_volume_precision": 2, "bid_list": [{"price": 138.39, "volume": 95000}], "ask_list": []}]}]);
        let b = Book::read(&data);
        assert_eq!(b.ticker, "NVDA");
        assert_eq!(b.venues.len(), 2);
        assert_eq!(b.venues[0].exchange, "NASDAQ");
        assert_eq!(b.venues[0].asks[0].count, None);
        assert_eq!(b.venues[1].bids[0].size, 950.0);
    }

    #[test]
    fn ticks_and_bars_read_moomoos_rest_names() {
        let t = Tick::list(&json!({"volume_precision": 0, "ticker_list": [
            {"sequence": 9, "time": 1710000000123i64, "price": 180.12, "volume": 100, "ticker_direction": "BUY", "period_type": "NORMAL"},
            {"time": 0, "price": 1.0, "volume": 1}]}));
        assert_eq!(t.len(), 1);
        assert_eq!((t[0].side.as_str(), t[0].size), ("BUY", 100.0));
        let b = Bar::list(&json!({"volume_precision": 0, "kline_list": [
            {"time_key": 1710000000000i64, "date": 20240309, "open": 1, "high": 2, "low": 0.5, "close": 1.5, "volume": 10}]}));
        assert_eq!(b[0].close, 1.5);
        assert_eq!(b[0].date, chrono::NaiveDate::from_ymd_opt(2024, 3, 9));
        let h = HistoryQuota::read(
            &json!({"total": 100, "used": 3, "reserved": 0, "available": 97,
            "details": [{"target_id": "x", "expires_at": 20}, {"target_id": "y", "expires_at": 10}]}),
        );
        assert_eq!((h.available, h.next_free_s), (97, Some(10)));
    }
}
