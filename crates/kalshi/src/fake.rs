use std::collections::HashMap;
use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};

static POINTED: Mutex<Vec<(PathBuf, String)>> = Mutex::new(Vec::new());

const CUT: u16 = 299;

pub fn point(root: &Path, base: &str) {
    let mut p = POINTED.lock().unwrap_or_else(|p| p.into_inner());
    p.retain(|x| x.0 != root);
    p.push((root.to_path_buf(), base.to_string()));
}

pub(crate) fn base_at(root: &Path) -> String {
    POINTED
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .iter()
        .find(|x| x.0 == root)
        .map(|x| x.1.clone())
        .unwrap_or_else(|| "http://127.0.0.1:9/trade-api/v2".into())
}

#[derive(Default)]
pub struct State {
    pub markets: HashMap<String, Value>,
    pub events: HashMap<String, String>,
    pub event_delay_ms: u64,
    pub fills_delay_ms: u64,
    pub orders_held_as: Option<Value>,
    pub candles: HashMap<String, Vec<Value>>,
    pub books: HashMap<String, Value>,
    pub books_next: Vec<Value>,
    pub margin_candles: HashMap<String, Vec<Value>>,
    pub history_500: bool,
    pub positions: HashMap<String, f64>,
    pub orders: Vec<Value>,
    pub fills: Vec<Value>,
    pub settlements: Vec<Value>,
    pub log: Vec<(String, String, Value)>,
    pub arrived: Vec<(String, String, std::time::Instant)>,
    pub create_then_500: bool,
    pub create_500_after: Option<u32>,
    pub reject_orders: bool,
    /// Every order is refused with this answer, as long as it stands.
    pub refuse: Option<(u16, &'static str)>,
    /// The next reads are answered with "too many requests", this many.
    pub reads_429: u32,
    /// What a "too many requests" answer says to wait, in seconds.
    pub retry_after: Option<u64>,
    /// Trading is paused on the whole exchange.
    pub paused: bool,
    pub refuse_503: bool,
    pub cancel_500: Vec<String>,
    pub cancels_500: bool,
    pub cancel_404: Vec<String>,
    pub reads_lag: bool,
    pub cash: Option<Vec<(i64, i64)>>,
    pub transfers: Vec<Value>,
    pub fill_at_most: Option<f64>,
    /// Kalshi's word for a take-now order filled in part: "canceled", not "executed".
    pub part_fill_canceled: bool,
    /// The next cancel of a resting buy finds this many more of it filled.
    pub fills_on_cancel: Option<f64>,
    pub asks_fill_at_most: Option<f64>,
    pub self_trade: bool,
    pub fills_at_own_price: bool,
    pub positions_lag: bool,
    pub positions_500: bool,
    pub delay_ms: u64,
    pub write_delay_ms: u64,
    pub cancel_delay_ms: u64,
    pub user: Option<String>,
    pub transfer_times: Option<i64>,
    pub lag_reads: u32,
    pub transfer_then_500: bool,
    pub transfer_503: bool,
    pub transfers_unlisted: bool,
    pub no_status: bool,
    pub no_fill_count: bool,
    pub order_500: Vec<String>,
    pub orders_500: bool,
    pub lists_500: bool,
    pub fills_500: bool,
    pub ioc_says_left: bool,
    pub reduce_not_capped: bool,
    pub answer_no_counts: bool,
    pub margin_off: bool,
    pub margin_view_403: bool,
    pub margin_403: Option<String>,
    pub margin_markets: Vec<Value>,
    pub margin_balances: Vec<Value>,
    pub margin_positions: Vec<Value>,
    pub margin_risk: Vec<Value>,
    pub trades: HashMap<String, Vec<Value>>,
    pub margin_books: HashMap<String, Value>,
    pub margin_trades: Vec<Value>,
    pub margin_funding: Vec<Value>,
    pub tags_by_categories: Option<Value>,
    pub series: Vec<Value>,
    pub series_500: bool,
    pub series_most: Option<usize>,
    pub finder_events: Vec<Value>,
    /// Off by default: each answer closes its connection, as before.
    pub keep_alive: bool,
    /// Slept once for each new connection: a stand-in for the secure handshake.
    pub connect_ms: u64,
    pub accepted: usize,
    lag_left: u32,
    old: Option<Box<Old>>,
    next: u64,
}

#[derive(Clone)]
struct Old {
    positions: HashMap<String, f64>,
    orders: Vec<Value>,
    fills: Vec<Value>,
    cash: Option<Vec<(i64, i64)>>,
    transfers: Vec<Value>,
}

pub struct Fake {
    pub base: String,
    pub state: Arc<Mutex<State>>,
}

impl Fake {
    pub fn start() -> Fake {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}/trade-api/v2", l.local_addr().unwrap());
        let state = Arc::new(Mutex::new(State::default()));
        let s = state.clone();
        std::thread::spawn(move || {
            for conn in l.incoming() {
                let Ok(mut c) = conn else { continue };
                let s = s.clone();
                std::thread::spawn(move || {
                    let (keep, connect) = {
                        let mut s = s.lock().unwrap();
                        s.accepted += 1;
                        (s.keep_alive, s.connect_ms)
                    };
                    std::thread::sleep(std::time::Duration::from_millis(connect));
                    let mut r = BufReader::new(c.try_clone().unwrap());
                    loop {
                        let mut first = String::new();
                        if r.read_line(&mut first).is_err() || first.trim().is_empty() {
                            return;
                        }
                        let mut len = 0usize;
                        loop {
                            let mut line = String::new();
                            if r.read_line(&mut line).is_err() || line.trim().is_empty() {
                                break;
                            }
                            if let Some((k, v)) = line.split_once(':')
                                && k.eq_ignore_ascii_case("content-length")
                            {
                                len = v.trim().parse().unwrap_or(0);
                            }
                        }
                        let mut body = vec![0u8; len];
                        let _ = r.read_exact(&mut body);
                        let body: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
                        let mut parts = first.split_whitespace();
                        let method = parts.next().unwrap_or("").to_string();
                        let path = parts
                            .next()
                            .unwrap_or("")
                            .trim_start_matches("/trade-api/v2")
                            .to_string();
                        let wait = {
                            let mut s = s.lock().unwrap();
                            s.arrived.push((
                                method.clone(),
                                path.clone(),
                                std::time::Instant::now(),
                            ));
                            if method == "GET" && path.starts_with("/events/") {
                                s.delay_ms.max(s.event_delay_ms)
                            } else if method == "GET" && path.starts_with("/portfolio/fills") {
                                s.delay_ms.max(s.fills_delay_ms)
                            } else if method == "GET" {
                                s.delay_ms
                            } else if method == "DELETE" {
                                s.delay_ms.max(s.write_delay_ms).max(s.cancel_delay_ms)
                            } else {
                                s.delay_ms.max(s.write_delay_ms)
                            }
                        };
                        std::thread::sleep(std::time::Duration::from_millis(wait));
                        let (code, out) = s.lock().unwrap().answer(&method, &path, &body);
                        let wait = s.lock().unwrap().retry_after.filter(|_| code == 429);
                        let wait = wait.map_or(String::new(), |n| format!("retry-after: {n}\r\n"));
                        let mut text = if out.is_null() {
                            String::new()
                        } else {
                            out.to_string()
                        };
                        let code = if code == CUT {
                            text.truncate(text.len() / 2);
                            200
                        } else {
                            code
                        };
                        let _ = write!(
                            c,
                            "HTTP/1.1 {code} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\n{wait}connection: {}\r\n\r\n{text}",
                            text.len(),
                            if keep { "keep-alive" } else { "close" }
                        );
                        if !keep {
                            return;
                        }
                    }
                });
            }
        });
        Fake { base, state }
    }

    pub fn market(&self, ticker: &str, bid: f64, ask: f64) {
        self.market_on(ticker, bid, ask, 0, 50.0);
    }

    /// The market's state, as Kalshi names it: active, inactive (paused), closed, finalized.
    pub fn status(&self, ticker: &str, status: &str) {
        let mut s = self.state.lock().unwrap();
        s.markets.get_mut(ticker).unwrap()["status"] = json!(status);
    }

    pub fn market_on(&self, ticker: &str, bid: f64, ask: f64, index: i64, volume: f64) {
        self.state.lock().unwrap().markets.insert(
            ticker.into(),
            json!({"ticker": ticker, "title": format!("Market {ticker}"), "status": "active", "exchange_index": index,
                "yes_bid_dollars": format!("{:.4}", bid / 100.0), "yes_ask_dollars": format!("{:.4}", ask / 100.0),
                "last_price_dollars": format!("{:.4}", bid / 100.0), "volume_fp": "100.00", "volume_24h_fp": format!("{volume:.2}"),
                "close_time": "2026-12-31T00:00:00Z"}),
        );
    }

    pub fn instrument(&self) {
        let now = chrono::Utc::now().timestamp() / 60 * 60;
        let t = "KXNBAGAME-26NOV29MIACLE-MIA";
        let e = "KXNBAGAME-26NOV29MIACLE";
        let d = |c: f64| format!("{:.4}", c / 100.0);
        let candles: Vec<Value> = (0..600)
            .rev()
            .map(|i| {
                let at = now - i * 60;
                let c = 42.0 + 12.0 * ((i as f64) / 40.0).sin();
                if i % 7 == 3 {
                    json!({"end_period_ts": at, "price": {"previous_dollars": d(c.round())}, "volume_fp": "0.00",
                        "yes_bid": {"close_dollars": d(c - 1.0), "open_dollars": d(c - 1.0)}, "yes_ask": {"close_dollars": d(c + 1.0), "open_dollars": d(c + 1.0)}})
                } else {
                    json!({"end_period_ts": at, "price": {"open_dollars": d((c - 1.0).round()), "high_dollars": d((c + 2.0).round()),
                        "low_dollars": d((c - 2.0).round()), "close_dollars": d(c.round()), "previous_dollars": d(c.round())}, "volume_fp": "12.00",
                        "yes_bid": {"close_dollars": d(c - 1.0), "open_dollars": d(c - 1.0)}, "yes_ask": {"close_dollars": d(c + 1.0), "open_dollars": d(c + 1.0)}})
                }
            })
            .collect();
        let level = |p: f64, n: f64| json!([d(p), format!("{n:.2}")]);
        let mut s = self.state.lock().unwrap();
        s.markets.insert(
            t.into(),
            json!({"ticker": t, "event_ticker": e, "title": "Miami at Cleveland Winner?", "yes_sub_title": "Miami", "no_sub_title": "Cleveland",
                "status": "active", "exchange_index": 0, "yes_bid_dollars": "0.4100", "yes_ask_dollars": "0.4300", "no_bid_dollars": "0.5700", "no_ask_dollars": "0.5900",
                "last_price_dollars": "0.4200", "volume_fp": "48210.00", "volume_24h_fp": "9120.00", "open_time": chrono::DateTime::from_timestamp(now - 3 * 86_400, 0).map(|t| t.to_rfc3339()),
                "close_time": chrono::DateTime::from_timestamp(now + 6 * 3600, 0).map(|t| t.to_rfc3339()),
                "rules_primary": "If Miami wins the Miami at Cleveland game originally scheduled for Nov 29, 2026, then the market resolves to Yes.",
                "rules_secondary": "If the game is not played by Dec 13, 2026, the market resolves to No.",
                "previous_price_dollars": "0.3900", "open_interest_fp": "15200.00", "yes_bid_size_fp": "130.00", "yes_ask_size_fp": "260.00"}),
        );
        s.trades.insert(
            t.into(),
            (0..3)
                .map(|i| json!({"trade_id": format!("fake-{i}"), "ticker": t, "count_fp": format!("{}.00", 5 + i),
                    "yes_price_dollars": d(41.0 + i as f64), "no_price_dollars": d(59.0 - i as f64), "taker_outcome_side": if i % 2 == 0 { "yes" } else { "no" },
                    "created_time": chrono::DateTime::from_timestamp(now - 60 * i, 0).map(|t| t.to_rfc3339())}))
                .collect(),
        );
        s.events.insert(e.into(), "Miami at Cleveland".into());
        s.candles.insert(t.into(), candles);
        s.books.insert(
            t.into(),
            json!({"orderbook_fp": {"yes_dollars": [level(37.0, 900.0), level(38.0, 410.0), level(39.0, 75.0), level(40.0, 220.0), level(41.0, 130.0)],
                "no_dollars": [level(53.0, 600.0), level(54.0, 95.0), level(55.0, 310.0), level(56.0, 48.0), level(57.0, 260.0)]}}),
        );
        s.positions.insert(t.into(), 5.0);
        let p = "KXETHPERP";
        s.margin_books.insert(
            p.into(),
            json!({"bids": [["1655.2000", "4.00"], ["1654.9000", "7.00"]], "asks": [["1656.1000", "2.00"], ["1657.0000", "5.00"]]}),
        );
        s.margin_trades.push(json!({"trade_id": "perp-1", "ticker": p, "count": "0.50", "price": "1655.5000",
            "created_time": chrono::DateTime::from_timestamp(now - 30, 0).map(|t| t.to_rfc3339()), "taker_side": "bid"}));
        s.margin_funding.push(json!({"market_ticker": p, "funding_time": "2026-12-12T21:00:00Z", "funding_rate": 0.00012, "mark_price": "1650.0000"}));
        s.margin_markets.push(json!({"ticker": p, "title": "Ethereum", "underlying_ticker": "ETH", "status": "active", "price": "1655.7000",
            "bid": "1655.2000", "bid_size_fp": "4.00", "ask": "1656.1000", "ask_size_fp": "2.00", "leverage_estimate": 4.9,
            "funding_cap": 0.02, "funding_deadband": 0.0001, "funding_limit_unit": "percentage", "schedule": null,
            "open_interest": "48120.00", "open_interest_notional_value_dollars": "7967230.8400", "volume_24h_notional_value_dollars": "1852144.8637"}));
        s.margin_candles.insert(
            p.into(),
            (0..600)
                .rev()
                .map(|i| {
                    let c = 1700.0 + 60.0 * ((i as f64) / 55.0).cos();
                    json!({"end_period_ts": now - i * 60, "price": {"open": format!("{:.4}", c - 3.0), "high": format!("{:.4}", c + 5.0),
                        "low": format!("{:.4}", c - 6.0), "close": format!("{c:.4}")}, "volume": "10.00"})
                })
                .collect(),
        );
        s.margin_balances = vec![
            json!({"subaccount": 1, "subaccount_type": "isolated", "account_equity": "40.000000",
            "available_balance": "20.0000", "initial_margin": "15.0000", "maintenance_margin": "8.0000",
            "position_value": "82.7850", "resting_orders_margin": "0.0000"}),
        ];
        s.margin_positions = vec![
            json!({"subaccount": 1, "subaccount_type": "isolated", "market_ticker": p,
            "position": "0.05", "entry_price": "1620.0000", "unrealized_pnl": "1.7850", "margin_used": "16.5000"}),
        ];
        s.margin_risk = vec![
            json!({"subaccount": 1, "subaccount_type": "isolated", "market_ticker": p, "position": "0.05",
            "mark_price": "1655.7000", "position_leverage": "4.9", "estimated_liquidation_price": "1338.4000"}),
        ];
    }

    pub fn finder(&self) {
        let now = chrono::Utc::now();
        let at = |mins: i64| (now + chrono::Duration::minutes(mins)).to_rfc3339();
        let series = json!({"rows": [
            ["KXBTC15M", "Bitcoin price up down", "Crypto", "fifteen_min", ["BTC", "15 min"], "11974159.00"],
            ["KXETH15M", "ETH 15M price up down", "Crypto", "fifteen_min", ["ETH", "15 min"], "1290955.00"],
            ["KXBTCD", "Bitcoin price Above/below", "Crypto", "hourly", ["Crypto", "Hourly", "Bitcoin"], "5729925033.00"],
            ["KXETHD", "Ethereum price Above/below", "Crypto", "hourly", ["Crypto", "Hourly", "Ethereum"], "142698987.00"],
            ["KXBTCMAX150", "Bitcoin above 150k this year", "Crypto", "annual", ["BTC"], "52000.00"],
            ["KXNLCRYPTO", "Netherlands crypto tax: whether it passes", "Crypto", "one_off", null, "900.00"],
            ["KXSOLMON", "Solana <b>monthly</b>", "Crypto", "monthly", ["SOL"], "4100.00"],
            ["KXGOLD15M", "Gold 15-minute", "Commodities", "fifteen_min", ["Metals"], "25177.00"],
            ["KXGOLDD", "Gold Daily", "Commodities", "daily", ["Gold", "Metals"], "17554.00"],
            ["KXNBAGAME", "Pro Basketball Game", "Sports", "custom", ["Basketball"], "880000.00"],
            ["KXAIMODEL", "Top AI model this week", "AI", "weekly", null, "300.00"]
        ]});
        let events = json!({"rows": [
            ["KXBTC15M-26NOV292000", "KXBTC15M", "BTC 15 min · $59,962.57 target", "Nov 29 - 7:45PM EST to 8:00PM EST"],
            ["KXETH15M-26NOV292000", "KXETH15M", "ETH 15 min · $1,655.40 target", "Nov 29 - 7:45PM EST to 8:00PM EST"],
            ["KXGOLD15M-26NOV292000", "KXGOLD15M", "Gold 15 min · $3,679.55 target", "Nov 29 - 7:45PM EST to 8:00PM EST"],
            ["KXBTCD-26NOV2921", "KXBTCD", "BTC price today at 9pm EST?", "On Nov 29, 2026 at 9pm EST"],
            ["KXBTCD-26NOV2922", "KXBTCD", "BTC price today at 10pm EST?", "On Nov 29, 2026 at 10pm EST"],
            ["KXNBAGAME-26NOV29MIACLE", "KXNBAGAME", "Miami at Cleveland", "Nov 29"]
        ]});
        let markets = json!({"rows": [
            ["KXBTC15M-26NOV292000-00", "KXBTC15M-26NOV292000", "BTC price up in next 15 mins?", "Target Price: $59,962.57", 37, 38, 660, 10],
            ["KXETH15M-26NOV292000-00", "KXETH15M-26NOV292000", "ETH price up in next 15 mins?", "Target Price: $1,655.40", 52, 54, 310, 10],
            ["KXGOLD15M-26NOV292000-45", "KXGOLD15M-26NOV292000", "Gold price up in next 15 mins?", "Target Price: $3,679.55", 45, 47, 120, 10],
            ["KXBTCD-26NOV2921-T59999.99", "KXBTCD-26NOV2921", "BTC price today at 9pm EST?", "$60,000 or above", 44, 46, 9100, 70],
            ["KXBTCD-26NOV2921-T60249.99", "KXBTCD-26NOV2921", "BTC price today at 9pm EST?", "$60,250 or above", 30, 32, 5400, 70],
            ["KXBTCD-26NOV2921-T60499.99", "KXBTCD-26NOV2921", "BTC price today at 9pm EST?", "$60,500 or above", 18, 20, 2100, 70],
            ["KXBTCD-26NOV2922-T59999.99", "KXBTCD-26NOV2922", "BTC price today at 10pm EST?", "$60,000 or above", 47, 49, 800, 130]
        ]});
        let rows = |v: &Value| v["rows"].as_array().cloned().unwrap_or_default();
        let d = |v: &Value| format!("{:.4}", v.as_f64().unwrap_or(0.0) / 100.0);
        let mut s = self.state.lock().unwrap();
        s.tags_by_categories = Some(json!({
            "AI": null,
            "Commodities": ["Metals", "Gold"],
            "Crypto": ["BTC", "15 min", "Hourly", "ETH", "SOL", "Crypto", "Bitcoin", "Ethereum"],
            "Sports": ["Basketball", "Soccer"],
        }));
        s.series = rows(&series)
            .iter()
            .map(|r| {
                json!({"ticker": r[0], "title": r[1], "category": r[2], "categories": [r[2]], "frequency": r[3],
                    "tags": r[4], "volume_fp": r[5], "fee_type": "quadratic", "fee_multiplier": 1,
                    "settlement_sources": [{"name": "CF Benchmarks", "url": "https://www.cfbenchmarks.com/"}],
                    "contract_url": "", "contract_terms_url": "", "additional_prohibitions": [], "exchange_index": 0})
            })
            .collect();
        s.finder_events = rows(&events)
            .iter()
            .map(|r| {
                json!({"event_ticker": r[0], "series_ticker": r[1], "title": r[2], "sub_title": r[3]})
            })
            .collect();
        for r in rows(&markets) {
            let closes = r[7].as_i64().unwrap_or(0);
            let vol = format!("{:.2}", r[6].as_f64().unwrap_or(0.0));
            let m = json!({"ticker": r[0], "event_ticker": r[1], "title": r[2], "yes_sub_title": r[3], "status": "active",
                "exchange_index": 0, "yes_bid_dollars": d(&r[4]), "yes_ask_dollars": d(&r[5]), "last_price_dollars": d(&r[4]),
                "volume_fp": vol, "volume_24h_fp": vol, "open_time": at(closes - 15), "close_time": at(closes)});
            s.markets.insert(r[0].as_str().unwrap_or("").to_string(), m);
        }
    }

    pub fn caught_up(&self) {
        let mut s = self.state.lock().unwrap();
        s.lag_reads = 0;
        s.lag_left = 0;
    }

    pub fn lag(&self, reads: u32) {
        self.state.lock().unwrap().lag_reads = reads;
    }

    pub fn hold(&self, ticker: &str, yes: f64) {
        self.state
            .lock()
            .unwrap()
            .positions
            .insert(ticker.into(), yes);
    }

    pub fn posts(&self) -> Vec<Value> {
        self.state
            .lock()
            .unwrap()
            .log
            .iter()
            .filter(|l| l.0 == "POST")
            .map(|l| l.2.clone())
            .collect()
    }

    pub fn arrivals(&self, method: &str, path: &str) -> Vec<std::time::Instant> {
        self.state
            .lock()
            .unwrap()
            .arrived
            .iter()
            .filter(|a| a.0 == method && a.1.starts_with(path))
            .map(|a| a.2)
            .collect()
    }

    pub fn resting(&self, ticker: &str, book_side: &str, yes_price: f64, n: f64) -> String {
        let mut s = self.state.lock().unwrap();
        s.next += 1;
        let id = format!("hand-{}", s.next);
        s.orders.push(json!({"order_id": id, "client_order_id": "", "ticker": ticker, "book_side": book_side,
            "yes_price_dollars": format!("{:.4}", yes_price / 100.0), "remaining_count_fp": format!("{n:.2}"),
            "fill_count_fp": "0.00", "status": "resting", "created_time": "2026-11-30T15:00:00Z"}));
        id
    }
}

fn unpercent(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = vec![];
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && let Some(x) = s
                .get(i + 1..i + 3)
                .and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(x);
            i += 3;
        } else {
            out.push(if b[i] == b'+' { b' ' } else { b[i] });
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn q<'a>(path: &'a str, key: &str) -> Option<&'a str> {
    path.split_once('?')?
        .1
        .split('&')
        .find_map(|kv| kv.strip_prefix(&format!("{key}=")))
}

impl State {
    fn series_of_event(&self, event: &str) -> Option<&str> {
        self.finder_events
            .iter()
            .find(|e| e["event_ticker"] == event)
            .and_then(|e| e["series_ticker"].as_str())
    }

    fn swap(&mut self, o: &mut Old) {
        std::mem::swap(&mut self.positions, &mut o.positions);
        std::mem::swap(&mut self.orders, &mut o.orders);
        std::mem::swap(&mut self.fills, &mut o.fills);
        std::mem::swap(&mut self.cash, &mut o.cash);
        std::mem::swap(&mut self.transfers, &mut o.transfers);
    }

    fn shown(&self, o: &Value, may_strip: bool) -> Value {
        let mut o = o.clone();
        if may_strip && self.no_status {
            o.as_object_mut().map(|m| m.remove("status"));
        }
        if may_strip && self.no_fill_count {
            o.as_object_mut().map(|m| m.remove("fill_count_fp"));
        }
        o
    }

    fn answer(&mut self, method: &str, path: &str, body: &Value) -> (u16, Value) {
        self.log.push((method.into(), path.into(), body.clone()));
        if method != "GET" && self.lag_reads > 0 {
            if self.lag_left == 0 || self.old.is_none() {
                self.old = Some(Box::new(Old {
                    positions: self.positions.clone(),
                    orders: self.orders.clone(),
                    fills: self.fills.clone(),
                    cash: self.cash.clone(),
                    transfers: self.transfers.clone(),
                }));
            }
            self.lag_left = self.lag_reads;
        }
        if method == "GET" && path.starts_with("/portfolio") && self.lag_left > 0 {
            if self.lag_left != u32::MAX {
                self.lag_left -= 1;
            }
            if let Some(mut old) = self.old.take() {
                self.swap(&mut old);
                let out = self.answer_now(method, path, body);
                self.swap(&mut old);
                self.old = Some(old);
                return out;
            }
        }
        self.answer_now(method, path, body)
    }

    fn answer_now(&mut self, method: &str, path: &str, body: &Value) -> (u16, Value) {
        let bare = path.split('?').next().unwrap_or("");
        if method == "GET" && self.reads_429 > 0 {
            self.reads_429 -= 1;
            return (429, json!({"error": {"code": "too_many_requests"}}));
        }
        match (method, bare) {
            ("GET", "/exchange/status") => (
                200,
                json!({"exchange_active": true, "trading_active": !self.paused}),
            ),
            ("GET", "/portfolio/balance") => {
                let cash = self.cash.clone().unwrap_or(vec![(0, 100_000)]);
                let rows: Vec<Value> = cash
                    .iter()
                    .map(|(i, c)| json!({"exchange_index": i, "balance": format!("{:.4}", *c as f64 / 100.0)}))
                    .collect();
                (
                    200,
                    json!({"balance": cash.iter().map(|x| x.1).sum::<i64>(), "portfolio_value": 0, "balance_breakdown": rows}),
                )
            }
            ("GET", "/portfolio/positions") if self.positions_500 => {
                (500, json!({"error": {"code": "internal"}}))
            }
            ("GET", "/portfolio/positions") => {
                let rows: Vec<Value> = self
                    .positions
                    .iter()
                    .filter(|(_, n)| **n != 0.0 && !self.positions_lag)
                    .map(|(t, n)| {
                        let price = self
                            .markets
                            .get(t)
                            .map(|m| crate::cents(&m["yes_bid_dollars"]).unwrap_or(50.0))
                            .unwrap_or(50.0);
                        let per = if *n > 0.0 { price } else { 100.0 - price };
                        json!({"ticker": t, "position_fp": format!("{n:.2}"),
                            "market_exposure_dollars": format!("{:.4}", n.abs() * per / 100.0),
                            "realized_pnl_dollars": "0.0000", "fees_paid_dollars": "0.0000"})
                    })
                    .collect();
                (200, json!({"market_positions": rows, "cursor": ""}))
            }
            ("GET", "/portfolio/orders") if self.lists_500 => {
                (500, json!({"error": {"code": "internal"}}))
            }
            ("GET", "/portfolio/orders") => {
                if self.reads_lag {
                    return (200, json!({"orders": [], "cursor": ""}));
                }
                let status = q(path, "status");
                let ticker = q(path, "ticker");
                let rows: Vec<Value> = self
                    .orders
                    .iter()
                    .filter(|o| status.is_none_or(|s| o["status"] == s))
                    .filter(|o| ticker.is_none_or(|t| o["ticker"] == t))
                    .map(|o| self.shown(o, status.is_none()))
                    .collect();
                (200, json!({"orders": rows, "cursor": ""}))
            }
            ("GET", p) if p.starts_with("/portfolio/orders/") => {
                let id = &p["/portfolio/orders/".len()..];
                if self.orders_500 || self.order_500.iter().any(|x| x == id) {
                    return (500, json!({"error": {"code": "internal"}}));
                }
                match self.orders.iter().find(|o| o["order_id"] == id) {
                    Some(o) => (200, json!({"order": self.shown(o, true)})),
                    None => (404, json!({"error": {"code": "not_found"}})),
                }
            }
            ("GET", "/portfolio/fills") if self.fills_500 => {
                (500, json!({"error": {"code": "internal"}}))
            }
            ("GET", "/portfolio/fills") => {
                if self.reads_lag {
                    return (200, json!({"fills": [], "cursor": ""}));
                }
                (200, json!({"fills": self.fills, "cursor": ""}))
            }
            ("GET", "/portfolio/settlements") => {
                (200, json!({"settlements": self.settlements, "cursor": ""}))
            }
            ("GET", p) if p.starts_with("/events/") => {
                let t = p["/events/".len()..].split('?').next().unwrap_or("");
                match self.events.get(t) {
                    Some(title) => (
                        200,
                        json!({"event": {"event_ticker": t, "title": title}, "markets": []}),
                    ),
                    None => (404, json!({"error": {"code": "not_found"}})),
                }
            }
            ("GET", "/markets/candlesticks") => {
                if self.history_500 {
                    return (500, json!({"error": {"code": "internal"}}));
                }
                let rows: Vec<Value> = q(path, "market_tickers")
                    .unwrap_or("")
                    .split(',')
                    .filter(|t| self.markets.contains_key(*t))
                    .map(|t| json!({"market_ticker": t, "candlesticks": self.candles.get(t).cloned().unwrap_or_default()}))
                    .collect();
                (200, json!({"markets": rows}))
            }
            ("GET", "/markets/trades") => {
                let t = q(path, "ticker").unwrap_or("");
                let rows = self.trades.get(t).cloned().unwrap_or_default();
                (200, json!({"trades": rows, "cursor": ""}))
            }
            ("GET", "/margin/trades") => {
                let t = q(path, "ticker").unwrap_or("");
                let rows: Vec<Value> = self
                    .margin_trades
                    .iter()
                    .filter(|x| x["ticker"] == t)
                    .cloned()
                    .collect();
                (200, json!({"trades": rows, "cursor": ""}))
            }
            ("GET", "/margin/funding_rates/historical") => {
                (200, json!({"funding_rates": self.margin_funding}))
            }
            ("GET", p) if p.starts_with("/margin/markets/") && p.ends_with("/orderbook") => {
                let t = p.split('/').nth(3).unwrap_or("");
                match self.margin_books.get(t) {
                    Some(b) => (200, json!({"orderbook": b})),
                    None => (200, json!({"orderbook": {"bids": [], "asks": []}})),
                }
            }
            ("GET", p) if p.starts_with("/markets/") && p.ends_with("/orderbook") => {
                let t = p.split('/').nth(2).unwrap_or("");
                if !self.books_next.is_empty() && self.markets.contains_key(t) {
                    return (200, self.books_next.remove(0));
                }
                match self.books.get(t) {
                    Some(b) => (200, b.clone()),
                    None if self.markets.contains_key(t) => (
                        200,
                        json!({"orderbook_fp": {"yes_dollars": [], "no_dollars": []}}),
                    ),
                    None => (404, json!({"error": {"code": "not_found"}})),
                }
            }
            ("GET", p) if p.starts_with("/margin/markets/") && self.margin_view_403 => (
                403,
                json!({"error": {"code": "permission_denied", "message": "user is not enabled for margin trading"}}),
            ),
            ("GET", p) if p.starts_with("/margin/markets/") => {
                let mut parts = p["/margin/markets/".len()..].split('/');
                let t = parts.next().unwrap_or("");
                let m = self
                    .margin_markets
                    .iter()
                    .find(|m| m["ticker"] == t)
                    .cloned();
                match (m, parts.next()) {
                    (None, _) => (404, json!({"error": {"code": "not_found"}})),
                    (Some(_), Some(_)) if self.history_500 => {
                        (500, json!({"error": {"code": "internal"}}))
                    }
                    (Some(_), Some(_)) => {
                        let c = self.margin_candles.get(t).cloned().unwrap_or_default();
                        (200, json!({"ticker": t, "candlesticks": c}))
                    }
                    (Some(m), None) => (200, json!({"market": m})),
                }
            }
            ("GET", p) if p.starts_with("/markets/") => {
                let t = &p["/markets/".len()..];
                match self.markets.get(t) {
                    Some(m) => (200, json!({"market": m})),
                    None => (404, json!({"error": {"code": "market_not_found"}})),
                }
            }
            ("GET", "/markets") => {
                let want: Option<Vec<&str>> = q(path, "tickers").map(|t| t.split(',').collect());
                let event = q(path, "event_ticker");
                let series = q(path, "series_ticker");
                let rows: Vec<Value> = self
                    .markets
                    .values()
                    .filter(|m| {
                        want.as_ref()
                            .is_none_or(|w| w.iter().any(|t| m["ticker"] == *t))
                    })
                    .filter(|m| {
                        let Some(e) = m["event_ticker"].as_str() else {
                            return true;
                        };
                        event.is_none_or(|x| x == e)
                            && series.is_none_or(|x| self.series_of_event(e) == Some(x))
                    })
                    .cloned()
                    .collect();
                (200, json!({"markets": rows, "cursor": ""}))
            }
            ("GET", "/search/tags_by_categories") => (
                200,
                json!({"tags_by_categories": self.tags_by_categories.clone().unwrap_or(json!({}))}),
            ),
            ("GET", "/series") if self.series_500 => (500, json!({"error": {"code": "internal"}})),
            ("GET", "/series") => {
                let cat = q(path, "category").map(unpercent);
                let tags: Option<Vec<String>> =
                    q(path, "tags").map(|t| unpercent(t).split(',').map(str::to_string).collect());
                let rows: Vec<Value> = self
                    .series
                    .iter()
                    .filter(|s| {
                        cat.as_ref().is_none_or(|c| {
                            s["category"] == c.as_str()
                                || s["categories"]
                                    .as_array()
                                    .is_some_and(|a| a.iter().any(|x| x == c.as_str()))
                        })
                    })
                    .filter(|s| {
                        tags.as_ref().is_none_or(|t| {
                            s["tags"].as_array().is_some_and(|a| {
                                a.iter().any(|x| t.iter().any(|w| x == w.as_str()))
                            })
                        })
                    })
                    .cloned()
                    .collect();
                if self.series_most.is_some_and(|n| rows.len() > n)
                    && path.contains("include_volume=true")
                {
                    return (CUT, json!({"series": rows}));
                }
                (200, json!({"series": rows}))
            }
            ("GET", p) if p.starts_with("/series/") => {
                if self.series_500 {
                    return (500, json!({"error": {"code": "internal"}}));
                }
                let t = &p["/series/".len()..];
                match self.series.iter().find(|s| s["ticker"] == t) {
                    Some(s) => (200, json!({"series": s})),
                    None => (404, json!({"error": {"code": "not_found"}})),
                }
            }
            ("GET", "/events") => {
                let series = q(path, "series_ticker");
                let limit: usize = q(path, "limit").and_then(|l| l.parse().ok()).unwrap_or(200);
                let rows: Vec<Value> = self
                    .finder_events
                    .iter()
                    .filter(|e| series.is_none_or(|s| e["series_ticker"] == s))
                    .map(|e| {
                        let mut e = e.clone();
                        let mut ms: Vec<Value> = self
                            .markets
                            .values()
                            .filter(|m| {
                                m["event_ticker"] == e["event_ticker"] && m["status"] == "active"
                            })
                            .cloned()
                            .collect();
                        ms.sort_by(|a, b| a["ticker"].as_str().cmp(&b["ticker"].as_str()));
                        e["markets"] = json!(ms);
                        e
                    })
                    .filter(|e| e["markets"].as_array().is_some_and(|m| !m.is_empty()))
                    .take(limit)
                    .collect();
                (200, json!({"events": rows, "cursor": "", "milestones": []}))
            }
            ("GET", "/margin/balance" | "/margin/risk") if self.margin_off => (
                403,
                json!({"error": {"code": "permission_denied", "message": self.margin_403.clone().unwrap_or("user is not enabled for margin trading".into())}}),
            ),
            ("GET", "/margin/markets") => (200, json!({"markets": self.margin_markets})),
            ("GET", "/margin/balance") => (
                200,
                json!({"settled_funds": "100.0000", "subaccount_balances": self.margin_balances}),
            ),
            ("GET", "/margin/positions") => (200, json!({"positions": self.margin_positions})),
            ("GET", "/margin/risk") => (
                200,
                json!({"total_position_notional": "0.0000", "total_maintenance_margin": "0.0000", "positions": self.margin_risk}),
            ),
            ("GET", "/margin/funding_rates/estimate") => (
                200,
                json!({"market_ticker": q(path, "ticker"), "funding_rate": 0.0001, "next_funding_time": "2026-11-30T05:00:00Z"}),
            ),
            ("POST", "/portfolio/events/orders") => self.create(body),
            ("POST", "/portfolio/intra_exchange_instance_transfer") if self.transfer_503 => {
                self.transfer_503 = false;
                (503, json!({"error": {"code": "service_unavailable"}}))
            }
            ("GET", p)
                if p.starts_with("/portfolio/intra_exchange_instance_transfers")
                    && self.transfers_unlisted =>
            {
                if p.ends_with("transfers") {
                    (200, json!({"transfers": []}))
                } else {
                    (404, json!({"error": {"code": "not_found"}}))
                }
            }
            ("POST", "/portfolio/intra_exchange_instance_transfer") => {
                let coid = body["client_transfer_id"].as_str().unwrap_or("");
                if self
                    .transfers
                    .iter()
                    .any(|t| t["client_transfer_id"] == coid)
                {
                    return (409, json!({"error": {"code": "conflict"}}));
                }
                let (from, to) = (
                    body["source_exchange_shard"].as_i64().unwrap_or(0),
                    body["destination_exchange_shard"].as_i64().unwrap_or(0),
                );
                let cents =
                    body["amount"].as_i64().unwrap_or(0) / 100 * self.transfer_times.unwrap_or(1);
                let cash = self.cash.get_or_insert(vec![(0, 100_000)]);
                if cash
                    .iter()
                    .find(|x| x.0 == from)
                    .is_none_or(|x| x.1 < cents)
                {
                    return (400, json!({"error": {"code": "insufficient_balance"}}));
                }
                for x in cash.iter_mut() {
                    if x.0 == from {
                        x.1 -= cents;
                    }
                    if x.0 == to {
                        x.1 += cents;
                    }
                }
                self.next += 1;
                let id = format!("tr-{}", self.next);
                self.transfers.push(json!({"transfer_id": id, "client_transfer_id": coid, "source": body["source"],
                    "destination": body["destination"], "source_exchange_shard": from, "destination_exchange_shard": to,
                    "amount": format!("{:.4}", cents as f64 / 100.0), "status": "complete", "created_ts": 1}));
                if self.transfer_then_500 {
                    self.transfer_then_500 = false;
                    return (500, json!({"error": {"code": "internal"}}));
                }
                (200, json!({"transfer_id": id}))
            }
            ("GET", "/portfolio/intra_exchange_instance_transfers") => {
                (200, json!({"transfers": self.transfers}))
            }
            ("GET", p) if p.starts_with("/portfolio/intra_exchange_instance_transfers/") => {
                let id = &p["/portfolio/intra_exchange_instance_transfers/".len()..];
                match self.transfers.iter().find(|t| t["transfer_id"] == id) {
                    Some(t) => (200, json!({"transfer": t})),
                    None => (404, json!({"error": {"code": "not_found"}})),
                }
            }
            ("DELETE", p) if p.starts_with("/portfolio/events/orders/") => {
                let id = p["/portfolio/events/orders/".len()..].to_string();
                if self.cancels_500 || self.cancel_500.contains(&id) {
                    return (500, json!({"error": {"code": "internal"}}));
                }
                if self.cancel_404.contains(&id) {
                    return (404, json!({"error": {"code": "not_found"}}));
                }
                match self
                    .orders
                    .iter_mut()
                    .find(|o| o["order_id"] == id.as_str() && o["status"] == "resting")
                {
                    Some(o) => {
                        if let Some(more) = self.fills_on_cancel.take() {
                            let filled = crate::count(&o["fill_count_fp"]) + more;
                            o["fill_count_fp"] = json!(format!("{filled:.2}"));
                            let ticker = o["ticker"].as_str().unwrap_or("").to_string();
                            *self.positions.entry(ticker).or_default() += more;
                        }
                        o["status"] = json!("canceled");
                        let n = o["remaining_count_fp"].clone();
                        o["remaining_count_fp"] = json!("0.00");
                        (200, json!({"order_id": id, "reduced_by": n}))
                    }
                    None => (404, json!({"error": {"code": "not_found"}})),
                }
            }
            _ => (
                404,
                json!({"error": {"code": "not_found", "message": "no such path"}}),
            ),
        }
    }

    fn create(&mut self, b: &Value) -> (u16, Value) {
        if self.reject_orders {
            return (400, json!({"error": {"code": "invalid_order"}}));
        }
        if let Some((status, code)) = self.refuse {
            return (status, json!({"error": {"code": code}}));
        }
        if self.refuse_503 {
            self.refuse_503 = false;
            return (503, json!({"error": {"code": "service_unavailable"}}));
        }
        let coid = b["client_order_id"].as_str().unwrap_or("").to_string();
        if !coid.is_empty()
            && self
                .orders
                .iter()
                .any(|o| o["client_order_id"] == coid.as_str())
        {
            return (409, json!({"error": {"code": "order_already_exists"}}));
        }
        let ticker = b["ticker"].as_str().unwrap_or("").to_string();
        let Some(m) = self.markets.get(&ticker).cloned() else {
            return (404, json!({"error": {"code": "market_not_found"}}));
        };
        if self.paused {
            return (409, json!({"error": {"code": "trading_is_paused"}}));
        }
        if m["status"] != "active" {
            return (409, json!({"error": {"code": "market_inactive"}}));
        }
        let index = m["exchange_index"].as_i64().unwrap_or(0);
        let funded = self
            .cash
            .as_ref()
            .is_none_or(|c| c.iter().any(|x| x.0 == index && x.1 > 0));
        if !funded && b["reduce_only"] != true {
            return (
                404,
                json!({"error": {"code": "insufficient_shard_balance", "message": "This account has no balance on the exchange index shard this market trades on"}}),
            );
        }
        let n = crate::count(&b["count"]);
        let price = crate::cents(&b["price"]).unwrap_or(0.0);
        let bid = b["side"] == "bid";
        let ask = crate::cents(&m["yes_ask_dollars"])
            .filter(|a| *a > 0.0)
            .unwrap_or(100.0);
        let best_bid = crate::cents(&m["yes_bid_dollars"]).unwrap_or(0.0);
        let crosses = if bid { price >= ask } else { price <= best_bid };
        let ioc = b["time_in_force"] == "immediate_or_cancel";
        let held = self.positions.get(&ticker).copied().unwrap_or(0.0);
        let mut fill = if crosses { n } else { 0.0 };
        if let Some(most) = self.fill_at_most {
            fill = fill.min(most);
        }
        if let Some(most) = self.asks_fill_at_most.filter(|_| !bid) {
            fill = fill.min(most);
        }
        let meets_own = self.orders.iter().any(|o| {
            let p = crate::cents(&o["yes_price_dollars"]).unwrap_or(0.0);
            o["ticker"] == ticker.as_str()
                && o["status"] == "resting"
                && o["book_side"] != b["side"]
                && if bid { p <= price } else { p >= price }
        });
        if self.self_trade && ioc && meets_own {
            fill = 0.0;
        }
        if b["reduce_only"] == true && !self.reduce_not_capped {
            let room = if bid { (-held).max(0.0) } else { held.max(0.0) };
            fill = fill.min(room);
        }
        let left = if ioc { 0.0 } else { n - fill };
        self.next += 1;
        let id = format!("ord-{}", self.next);
        let status = if left > 0.0 {
            "resting"
        } else if fill > 0.0 && !(fill < n && self.part_fill_canceled) {
            "executed"
        } else {
            "canceled"
        };
        let user = self.user.clone().unwrap_or("u-1".into());
        let mut held_as = json!({"book_side": b["side"], "outcome_side": if bid { "yes" } else { "no" },
            "no_price_dollars": format!("{:.4}", 1.0 - price / 100.0)});
        if let Some(h) = &self.orders_held_as {
            held_as = h.clone();
        }
        self.orders.push(json!({"order_id": id, "client_order_id": coid, "ticker": ticker, "user_id": user,
            "book_side": held_as["book_side"], "outcome_side": held_as["outcome_side"], "action": held_as["action"],
            "side": held_as["side"], "no_price_dollars": held_as["no_price_dollars"], "yes_price_dollars": b["price"], "status": status,
            "remaining_count_fp": format!("{left:.2}"), "fill_count_fp": format!("{fill:.2}"),
            "initial_count_fp": format!("{n:.2}"), "created_time": chrono::Utc::now().to_rfc3339()}));
        if fill > 0.0 {
            let at = match (self.fills_at_own_price, bid) {
                (true, _) => price,
                (false, true) => ask,
                (false, false) => best_bid,
            };
            *self.positions.entry(ticker.clone()).or_default() += if bid { fill } else { -fill };
            self.fills.push(
                json!({"fill_id": format!("f-{}", self.next), "order_id": id, "ticker": ticker,
                "book_side": b["side"], "count_fp": format!("{fill:.2}"),
                "yes_price_dollars": format!("{:.4}", at / 100.0), "fee_cost": "0.0200",
                "created_time": chrono::Utc::now().to_rfc3339()}),
            );
        }
        if let Some(k) = self.create_500_after {
            if k == 0 {
                self.create_500_after = None;
                self.create_then_500 = true;
            } else {
                self.create_500_after = Some(k - 1);
            }
        }
        if self.create_then_500 {
            self.create_then_500 = false;
            return (500, json!({"error": {"code": "internal"}}));
        }
        if self.answer_no_counts {
            return (
                201,
                json!({"order_id": id, "client_order_id": coid, "ts_ms": 1}),
            );
        }
        let said_left = if ioc && self.ioc_says_left {
            n - fill
        } else {
            left
        };
        (
            201,
            json!({"order_id": id, "client_order_id": coid, "fill_count": format!("{fill:.2}"),
            "remaining_count": format!("{said_left:.2}"), "ts_ms": 1}),
        )
    }
}
