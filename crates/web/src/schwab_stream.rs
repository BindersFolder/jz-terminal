use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::io::ErrorKind;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use chrono::Utc;
use schwab::streamer::{self, StreamerInfo, StreamerPrefs};
use serde_json::{Value, json};
use tokio::sync::broadcast;
use tungstenite::Message;
use tungstenite::client::IntoClientRequest;

use crate::vendors;

const STREAM_CONNECT_WAIT: Duration = Duration::from_secs(10);
const STREAM_TICK: Duration = Duration::from_secs(1);
const STREAM_PING: Duration = Duration::from_secs(30);
const STREAM_QUIET: Duration = Duration::from_secs(45);
pub(crate) const IDLE_AFTER: Duration = Duration::from_secs(60);
const WANT_TTL: Duration = Duration::from_secs(90);
const INFO_CACHE_TTL: Duration = Duration::from_secs(900);
const BOOK_STALE_AFTER: Duration = Duration::from_secs(120);

const MAX_L1_SYMS: usize = 100;
const MAX_BOOK_SYMS: usize = 10;
const MAX_CACHED_QUOTES: usize = 200;
const RECENT_TRADES_MAX: usize = 120;
const RECENT_TICKS_RETURNED: usize = 60;

const LEVELONE_FIELDS: &str = "0,1,2,3,4,5,8,9,10,11,12,17,18,29,34,35,42";
const BOOK_FIELDS: &str = "0,1,2,3";
const TIMESALE_FIELDS: &str = "0,1,2,3,4";

#[derive(Clone, Debug, Default)]
pub struct SchwabLiveQuote {
    pub symbol: String,
    pub bid: Option<f64>,
    pub ask: Option<f64>,
    pub last: Option<f64>,
    pub bid_size: Option<f64>,
    pub ask_size: Option<f64>,
    pub total_volume: Option<f64>,
    pub last_size: Option<f64>,
    pub high: Option<f64>,
    pub low: Option<f64>,
    pub close: Option<f64>,
    pub open: Option<f64>,
    pub net_change: Option<f64>,
    pub regular_last: Option<f64>,
    pub quote_time: Option<i64>,
    pub trade_time: Option<i64>,
    pub change_pct: Option<f64>,
    pub updated: Option<Instant>,
}

impl SchwabLiveQuote {
    pub fn to_json(&self) -> Value {
        let now_ms = Utc::now().timestamp_millis();
        let ref_ms = self.quote_time.or(self.trade_time);
        let age_s = ref_ms.map(|t| (now_ms - t).div_euclid(1000).max(0));
        json!({
            "symbol": self.symbol,
            "last": self.last,
            "bid": self.bid,
            "ask": self.ask,
            "bid_size": self.bid_size,
            "ask_size": self.ask_size,
            "open": self.open,
            "high": self.high,
            "low": self.low,
            "close": self.close,
            "prev_close": self.close,
            "volume": self.total_volume,
            "last_size": self.last_size,
            "trade_size": self.last_size,
            "net_change": self.net_change,
            "net_pct": self.change_pct,
            "change_pct": self.change_pct,
            "regular_last": self.regular_last,
            "regular_time": self.trade_time,
            "regular_trade_time": self.trade_time,
            "quote_time": self.quote_time,
            "trade_time": self.trade_time,
            "age_s": age_s,
            "realtime": true,
            "stream_connected": true,
            "src": "Schwab Streamer (real-time)",
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct BookLevel {
    pub price: f64,
    pub size: f64,
    pub count: Option<u64>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BookVenue {
    pub exchange: String,
    pub bids: Vec<BookLevel>,
    pub asks: Vec<BookLevel>,
    pub time_ms: Option<i64>,
}

#[derive(Clone, Debug)]
pub struct SchwabBookSnap {
    pub venues: Vec<BookVenue>,
    pub time_ms: Option<i64>,
    pub updated: Instant,
}

#[derive(Clone, Debug, Default)]
pub struct SchwabSymbolBooks {
    pub nasdaq: Option<SchwabBookSnap>,
    pub nyse: Option<SchwabBookSnap>,
}

impl SchwabSymbolBooks {
    pub fn merged_venues(&self, now: Instant) -> (Vec<BookVenue>, Option<i64>) {
        let mut venues = Vec::new();
        let mut latest_ms: Option<i64> = None;
        for snap in [self.nasdaq.as_ref(), self.nyse.as_ref()]
            .into_iter()
            .flatten()
        {
            if now.duration_since(snap.updated) > BOOK_STALE_AFTER {
                continue;
            }
            if let Some(ms) = snap.time_ms {
                latest_ms = Some(latest_ms.map_or(ms, |cur| cur.max(ms)));
            }
            venues.extend(snap.venues.iter().cloned());
        }
        (venues, latest_ms)
    }
}

fn venues_to_json(venues: &[BookVenue]) -> Value {
    let side = |levels: &[BookLevel]| -> Vec<Value> {
        levels
            .iter()
            .map(|l| json!({"price": l.price, "size": l.size, "count": l.count}))
            .collect()
    };
    json!(
        venues
            .iter()
            .map(|v| {
                json!({
                    "exchange": v.exchange,
                    "bids": side(&v.bids),
                    "asks": side(&v.asks),
                    "time_ms": v.time_ms,
                })
            })
            .collect::<Vec<_>>()
    )
}

#[derive(Clone, Debug, PartialEq)]
pub struct SchwabTick {
    pub time: i64,
    pub time_ms: i64,
    pub price: f64,
    pub size: f64,
    pub side: &'static str,
    /// Its number, where the service gives one.
    seq: Option<i64>,
}

impl SchwabTick {
    pub fn to_json(&self) -> Value {
        json!({
            "time": self.time,
            "time_ms": self.time_ms,
            "price": self.price,
            "size": self.size,
            "side": self.side,
        })
    }
}

#[derive(Clone, Debug)]
pub enum SchwabEvent {
    Quote {
        symbol: String,
        payload: Value,
    },
    Book {
        symbol: String,
        venues: Value,
        time_ms: Option<i64>,
        src: String,
    },
    Tick {
        symbol: String,
        tick: Value,
    },
    Status {
        connected: bool,
        error: Option<String>,
        signed_out: bool,
    },
}

/// Shares traded, as sums.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Traded {
    pub all: f64,
    /// Bought at the ask.
    pub at_ask: f64,
}

/// One stock's trades of the last minute, summed by the second, since it is heard without a gap.
struct Minute {
    since_ms: i64,
    secs: BTreeMap<i64, Traded>,
}

impl Minute {
    fn add(&mut self, t: &SchwabTick) {
        if t.time_ms < self.since_ms {
            return;
        }
        let sec = t.time_ms.div_euclid(1000);
        let sum = self.secs.entry(sec).or_default();
        sum.all += t.size;
        if t.side == "BUY" {
            sum.at_ask += t.size;
        }
        let newest = self.secs.last_key_value().map_or(sec, |(k, _)| *k);
        self.secs.retain(|k, _| *k > newest - 60);
    }
}

#[derive(Default)]
struct StreamInner {
    connected: bool,
    last_error: Option<String>,
    signed_out: bool,
    want_l1: HashMap<String, Instant>,
    want_book: HashMap<String, Instant>,
    /// The stocks of AskJ's list, and when they were last named.
    listed: Option<(Instant, Vec<String>)>,
    quotes: HashMap<String, SchwabLiveQuote>,
    books: HashMap<String, SchwabSymbolBooks>,
    recent_trades: HashMap<String, VecDeque<SchwabTick>>,
    native_timesale: BTreeSet<String>,
    /// Quotes asked for anew: what the volume grew by meanwhile is no single trade.
    gaps: BTreeSet<String>,
    minutes: HashMap<String, Minute>,
}

impl StreamInner {
    fn listed(&self) -> &[String] {
        self.listed.as_ref().map_or(&[], |(_, l)| l)
    }

    /// Lets go of what nobody asked for lately.
    fn tidy(&mut self, now: Instant) {
        let held = |at: &Instant| now.duration_since(*at) < WANT_TTL;
        self.want_l1.retain(|_, at| held(at));
        self.want_book.retain(|_, at| held(at));
        self.listed = self.listed.take().filter(|(at, _)| held(at));
        let mut minutes = std::mem::take(&mut self.minutes);
        minutes.retain(|k, _| self.counted(k));
        self.minutes = minutes;
    }

    /// Its trades are summed: a screen shows its book, or it is on the list.
    fn counted(&self, sym: &str) -> bool {
        self.want_book.contains_key(sym) || self.listed().iter().any(|l| l == sym)
    }

    fn heard(&mut self, sym: &str, at_ms: Option<i64>) {
        if !self.minutes.contains_key(sym) && self.counted(sym) {
            let since_ms = at_ms.unwrap_or_else(|| Utc::now().timestamp_millis());
            let secs = BTreeMap::new();
            self.minutes
                .insert(sym.to_string(), Minute { since_ms, secs });
        }
    }
}

pub struct SchwabStream {
    inner: Mutex<StreamInner>,
    runner_on: Arc<AtomicBool>,
    tx: broadcast::Sender<SchwabEvent>,
    cached_info: Mutex<Option<(Instant, StreamerPrefs)>>,
}

impl Default for SchwabStream {
    fn default() -> Self {
        let (tx, _) = broadcast::channel(1024);
        Self {
            inner: Mutex::new(StreamInner::default()),
            runner_on: Arc::new(AtomicBool::new(false)),
            tx,
            cached_info: Mutex::new(None),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StreamEnd {
    Idle,
    AuthFailed,
    Closed,
}

enum FrameAction {
    None,
    Activity,
    LoginOk,
    LoginFailed,
}

/// A build that never reaches Schwab: a test, or the practice server.
fn no_streamer() -> bool {
    vendors::outside_stream_base("wss://streamer-api.schwab.com").starts_with("ws://127.0.0.1")
}

fn pos_f64(v: &Value) -> Option<f64> {
    v.as_f64().filter(|x| x.is_finite() && *x > 0.0)
}

fn non_neg_f64(v: &Value) -> Option<f64> {
    v.as_f64().filter(|x| x.is_finite() && *x >= 0.0)
}

fn finite_f64(v: &Value) -> Option<f64> {
    v.as_f64().filter(|x| x.is_finite() && *x > -999_999_999.0)
}

fn ms_val(v: &Value) -> Option<i64> {
    v.as_i64()
        .or_else(|| v.as_f64().filter(|x| x.is_finite()).map(|x| x as i64))
        .or_else(|| v.as_str().and_then(|s| s.parse::<i64>().ok()))
}

fn u64_val(v: &Value) -> Option<u64> {
    v.as_u64()
        .or_else(|| v.as_i64().filter(|x| *x >= 0).map(|x| x as u64))
}

fn classify_side(px: f64, bid: Option<f64>, ask: Option<f64>) -> &'static str {
    if ask.is_some_and(|a| a > 0.0 && px >= a) {
        "BUY"
    } else if bid.is_some_and(|b| b > 0.0 && px <= b) {
        "SELL"
    } else {
        ""
    }
}

fn scrub_msg(raw: &str, info: &StreamerInfo) -> String {
    let mut s = raw.trim().to_string();
    for secret in [
        info.access_token.as_str(),
        info.customer_id.as_str(),
        info.correl_id.as_str(),
    ] {
        if !secret.is_empty() {
            s = s.replace(secret, "[hidden]");
        }
    }
    s.chars().take(240).collect()
}

fn parse_book_side(
    arr: Option<&Vec<Value>>,
    is_bid: bool,
    fallback_exchange: &str,
    by_venue: &mut BTreeMap<String, (Vec<BookLevel>, Vec<BookLevel>)>,
) {
    let Some(levels) = arr else {
        return;
    };
    for lvl in levels {
        let price = lvl.get("0").or_else(|| lvl.get("price")).and_then(pos_f64);
        let Some(price) = price else {
            continue;
        };
        let total_vol = lvl
            .get("1")
            .or_else(|| lvl.get("volume"))
            .and_then(non_neg_f64)
            .unwrap_or(0.0);
        let count = lvl.get("2").and_then(u64_val);
        let nested = lvl.get("3").and_then(Value::as_array);

        if let Some(items) = nested
            && !items.is_empty()
        {
            let mut added_any = false;
            for item in items {
                let mpid = item
                    .get("0")
                    .or_else(|| item.get("exchange"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(fallback_exchange)
                    .to_ascii_uppercase();
                let vol = item
                    .get("1")
                    .or_else(|| item.get("volume"))
                    .and_then(non_neg_f64)
                    .unwrap_or(0.0);
                let entry = by_venue.entry(mpid).or_default();
                let side_vec = if is_bid { &mut entry.0 } else { &mut entry.1 };
                side_vec.push(BookLevel {
                    price,
                    size: vol,
                    count: None,
                });
                added_any = true;
            }
            if added_any {
                continue;
            }
        }
        let entry = by_venue.entry(fallback_exchange.to_string()).or_default();
        let side_vec = if is_bid { &mut entry.0 } else { &mut entry.1 };
        side_vec.push(BookLevel {
            price,
            size: total_vol,
            count,
        });
    }
}

fn parse_book_content(
    item: &Value,
    is_nasdaq: bool,
    frame_ts: Option<i64>,
    now: Instant,
) -> Option<(String, SchwabBookSnap)> {
    let sym = item
        .get("key")
        .or_else(|| item.get("0"))
        .and_then(Value::as_str)
        .map(|s| s.trim().to_ascii_uppercase())
        .filter(|s| !s.is_empty())?;
    let time_ms = item.get("1").and_then(ms_val).or(frame_ts);
    let fallback = if is_nasdaq { "NASDAQ" } else { "NYSE" };
    let mut by_venue: BTreeMap<String, (Vec<BookLevel>, Vec<BookLevel>)> = BTreeMap::new();
    parse_book_side(
        item.get("2").and_then(Value::as_array),
        true,
        fallback,
        &mut by_venue,
    );
    parse_book_side(
        item.get("3").and_then(Value::as_array),
        false,
        fallback,
        &mut by_venue,
    );

    let venues = by_venue
        .into_iter()
        .map(|(exchange, (mut bids, mut asks))| {
            bids.sort_by(|a, b| b.price.total_cmp(&a.price));
            asks.sort_by(|a, b| a.price.total_cmp(&b.price));
            BookVenue {
                exchange,
                bids,
                asks,
                time_ms,
            }
        })
        .collect();
    Some((
        sym,
        SchwabBookSnap {
            venues,
            time_ms,
            updated: now,
        },
    ))
}

impl SchwabStream {
    fn lock(&self) -> std::sync::MutexGuard<'_, StreamInner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn subscribe(&self) -> broadcast::Receiver<SchwabEvent> {
        self.tx.subscribe()
    }

    pub fn connected(&self) -> bool {
        self.lock().connected
    }

    pub fn last_error(&self) -> Option<(String, bool)> {
        let s = self.lock();
        s.last_error.clone().map(|e| (e, s.signed_out))
    }

    pub fn want(&self, sym: &str, book: bool) {
        let sym = sym.trim().to_ascii_uppercase();
        if sym.is_empty() {
            return;
        }
        let now = Instant::now();
        let mut s = self.lock();
        s.tidy(now);
        if !s.want_l1.contains_key(&sym)
            && s.want_l1.len() >= MAX_L1_SYMS
            && let Some(oldest) = s
                .want_l1
                .iter()
                .min_by_key(|(_, at)| *at)
                .map(|(k, _)| k.clone())
        {
            s.want_l1.remove(&oldest);
        }
        s.want_l1.insert(sym.clone(), now);
        if book {
            if !s.want_book.contains_key(&sym)
                && s.want_book.len() >= MAX_BOOK_SYMS
                && let Some(oldest) = s
                    .want_book
                    .iter()
                    .min_by_key(|(_, at)| *at)
                    .map(|(k, _)| k.clone())
            {
                s.want_book.remove(&oldest);
            }
            s.want_book.insert(sym, now);
        }
    }

    /// The stocks of AskJ's list: their books and trades stay, in the room the screens leave.
    pub(crate) fn want_listed(&self, syms: &[String]) {
        let now = Instant::now();
        let mut s = self.lock();
        s.listed = (!syms.is_empty()).then(|| (now, syms.to_vec()));
        s.tidy(now);
    }

    fn wanted_sets(&self) -> (BTreeSet<String>, BTreeSet<String>) {
        let mut s = self.lock();
        s.tidy(Instant::now());
        let mut book: BTreeSet<String> = s.want_book.keys().cloned().collect();
        for sym in s.listed() {
            if book.len() < MAX_BOOK_SYMS {
                book.insert(sym.clone());
            }
        }
        let l1 = s.want_l1.keys().chain(&book).chain(s.listed());
        let l1 = l1.cloned().collect();
        // One that lost its place is sent no trades: they are read from its quote again.
        s.native_timesale.retain(|k| book.contains(k));
        (l1, book)
    }

    /// A new connection: nothing was heard since the one before.
    fn begin(&self) {
        let mut s = self.lock();
        s.native_timesale.clear();
        s.minutes.clear();
    }

    /// What traded in the minute before `now_ms`, and for how many seconds of it this stock was
    /// heard. None while it is not.
    pub fn last_minute(&self, sym: &str, now_ms: i64) -> Option<(Traded, i64)> {
        let s = self.lock();
        let m = s.minutes.get(sym).filter(|_| s.connected)?;
        let from = now_ms.div_euclid(1000) - 60;
        let mut sum = Traded::default();
        for (_, t) in m.secs.range(from + 1..) {
            sum.all += t.all;
            sum.at_ask += t.at_ask;
        }
        Some((sum, (now_ms - m.since_ms).div_euclid(1000).clamp(0, 60)))
    }

    /// One frame as Schwab would send it, for the tests and the practice server. A build that
    /// reaches Schwab takes none.
    #[doc(hidden)]
    pub fn feed(&self, frame: &Value) {
        if !no_streamer() {
            return;
        }
        let none = || String::new().into();
        let info = StreamerInfo {
            socket_url: String::new(),
            customer_id: none(),
            correl_id: none(),
            channel: String::new(),
            function_id: String::new(),
            access_token: none(),
            access_until: Utc::now(),
        };
        self.set_status(true, None, false);
        self.wanted_sets();
        self.apply_frame(&frame.to_string(), &info, &mut false);
    }

    /// The stocks whose trades arrive now.
    pub(crate) fn carried(&self) -> BTreeSet<String> {
        if self.connected() {
            self.wanted_sets().0
        } else {
            BTreeSet::new()
        }
    }

    pub fn live_quote(&self, sym: &str, max_age: Duration) -> Option<Value> {
        let sym = sym.trim().to_ascii_uppercase();
        let s = self.lock();
        let q = s.quotes.get(&sym)?;
        let updated = q.updated?;
        if updated.elapsed() > max_age {
            return None;
        }
        q.last?;
        let mut v = q.to_json();
        v["stream_connected"] = json!(s.connected);
        Some(v)
    }

    pub fn live_book(&self, sym: &str) -> Option<(Value, Option<i64>, String)> {
        let sym = sym.trim().to_ascii_uppercase();
        let s = self.lock();
        let b = s.books.get(&sym)?;
        let (venues, time_ms) = b.merged_venues(Instant::now());
        if venues.is_empty() {
            return None;
        }
        Some((
            venues_to_json(&venues),
            time_ms,
            "Schwab Streamer (NASDAQ + NYSE Level 2)".to_string(),
        ))
    }

    pub fn recent_ticks(&self, sym: &str) -> Vec<Value> {
        let sym = sym.trim().to_ascii_uppercase();
        let s = self.lock();
        s.recent_trades
            .get(&sym)
            .map(|q| {
                q.iter()
                    .rev()
                    .take(RECENT_TICKS_RETURNED)
                    .map(SchwabTick::to_json)
                    .collect()
            })
            .unwrap_or_default()
    }

    fn set_status(&self, connected: bool, error: Option<String>, signed_out: bool) {
        let changed = {
            let mut s = self.lock();
            let c = s.connected != connected || s.last_error != error || s.signed_out != signed_out;
            s.connected = connected;
            s.last_error = error.clone();
            s.signed_out = signed_out;
            c
        };
        if changed {
            let _ = self.tx.send(SchwabEvent::Status {
                connected,
                error,
                signed_out,
            });
        }
    }

    fn push_tick_locked(s: &mut StreamInner, sym: &str, tick: SchwabTick) -> bool {
        if !s.recent_trades.contains_key(sym)
            && s.recent_trades.len() >= MAX_CACHED_QUOTES
            && let Some(oldest) = s
                .recent_trades
                .iter()
                .min_by_key(|(_, q)| q.back().map(|t| t.time_ms).unwrap_or(0))
                .map(|(k, _)| k.clone())
        {
            s.recent_trades.remove(&oldest);
        }
        let q = s.recent_trades.entry(sym.to_string()).or_default();
        if q.back().is_some_and(|prev| match (prev.seq, tick.seq) {
            (Some(a), Some(b)) => a == b,
            _ => {
                prev.time_ms == tick.time_ms
                    && (prev.price - tick.price).abs() < 1e-9
                    && (prev.size - tick.size).abs() < 1e-9
            }
        }) {
            return false;
        }
        q.push_back(tick);
        while q.len() > RECENT_TRADES_MAX {
            q.pop_front();
        }
        true
    }

    fn apply_levelone_item(&self, item: &Value, frame_ts: Option<i64>, now: Instant) {
        let Some(sym) = item
            .get("key")
            .or_else(|| item.get("0"))
            .and_then(Value::as_str)
            .map(|s| s.trim().to_ascii_uppercase())
            .filter(|s| !s.is_empty())
        else {
            return;
        };

        let (quote_ev, tick_ev) = {
            let mut s = self.lock();
            s.heard(&sym, frame_ts);
            let after_a_gap = s.gaps.remove(&sym);
            if !s.quotes.contains_key(&sym)
                && s.quotes.len() >= MAX_CACHED_QUOTES
                && let Some(oldest) = s
                    .quotes
                    .iter()
                    .min_by_key(|(_, q)| q.updated)
                    .map(|(k, _)| k.clone())
            {
                s.quotes.remove(&oldest);
            }
            let q = s
                .quotes
                .entry(sym.clone())
                .or_insert_with(|| SchwabLiveQuote {
                    symbol: sym.clone(),
                    ..Default::default()
                });
            let prev_last = q.last;
            let prev_trade_time = q.trade_time;
            let prev_total_vol = q.total_volume.filter(|_| !after_a_gap);

            let has_last = item.get("3").and_then(pos_f64).is_some();
            let has_trade_time = item.get("35").and_then(ms_val).is_some();
            let has_total_vol = item.get("8").and_then(non_neg_f64).is_some();

            if let Some(v) = item.get("1").and_then(pos_f64) {
                q.bid = Some(v);
            }
            if let Some(v) = item.get("2").and_then(pos_f64) {
                q.ask = Some(v);
            }
            if let Some(v) = item.get("3").and_then(pos_f64) {
                q.last = Some(v);
            }
            if let Some(v) = item.get("4").and_then(non_neg_f64) {
                q.bid_size = Some(v);
            }
            if let Some(v) = item.get("5").and_then(non_neg_f64) {
                q.ask_size = Some(v);
            }
            if let Some(v) = item.get("8").and_then(non_neg_f64) {
                q.total_volume = Some(v);
            }
            if let Some(v) = item.get("9").and_then(non_neg_f64) {
                q.last_size = Some(v);
            }
            if let Some(v) = item.get("10").and_then(pos_f64) {
                q.high = Some(v);
            }
            if let Some(v) = item.get("11").and_then(pos_f64) {
                q.low = Some(v);
            }
            if let Some(v) = item.get("12").and_then(pos_f64) {
                q.close = Some(v);
            }
            if let Some(v) = item.get("17").and_then(pos_f64) {
                q.open = Some(v);
            }
            if let Some(v) = item.get("18").and_then(finite_f64) {
                q.net_change = Some(v);
            }
            if let Some(v) = item.get("29").and_then(pos_f64) {
                q.regular_last = Some(v);
            }
            if let Some(v) = item.get("34").and_then(ms_val) {
                q.quote_time = Some(v);
            }
            if let Some(v) = item.get("35").and_then(ms_val) {
                q.trade_time = Some(v);
            }
            if let Some(v) = item.get("42").and_then(finite_f64) {
                q.change_pct = Some(v);
            } else if let (Some(chg), Some(close)) = (q.net_change, q.close)
                && close > 0.0
            {
                q.change_pct = Some((chg / close) * 100.0);
            }
            q.updated = Some(now);

            let quote_payload = q.to_json();
            let bid = q.bid;
            let ask = q.ask;
            let px = q.last;
            let new_trade_time = q.trade_time;
            let new_total_vol = q.total_volume;
            let last_size = q.last_size;

            let time_advanced = match (new_trade_time, prev_trade_time) {
                (Some(n), Some(p)) => n > p,
                (Some(_), None) => true,
                _ => false,
            };
            let vol_advanced = match (new_total_vol, prev_total_vol) {
                (Some(n), Some(p)) => n > p,
                _ => false,
            };
            let last_changed = match (px, prev_last) {
                (Some(n), Some(p)) => (n - p).abs() > 1e-9,
                (Some(_), None) => true,
                _ => false,
            };

            let maybe_tick = if !s.native_timesale.contains(&sym)
                && (has_last || has_trade_time || has_total_vol)
                && (time_advanced || vol_advanced || last_changed)
            {
                px.and_then(|price| {
                    let vol_delta = new_total_vol
                        .zip(prev_total_vol)
                        .map(|(n, p)| (n - p).max(0.0))
                        .filter(|d| *d > 0.0);
                    let size = vol_delta.or(last_size).unwrap_or(0.0);
                    let time_ms = new_trade_time
                        .or(frame_ts)
                        .unwrap_or_else(|| Utc::now().timestamp_millis());
                    let tick = SchwabTick {
                        time: crate::ny_wall(time_ms.div_euclid(1000)),
                        time_ms,
                        price,
                        size,
                        side: classify_side(price, bid, ask),
                        seq: None,
                    };
                    // The day's shares since the frame before. Without one before, the last trade
                    // may be an old one.
                    if vol_delta.is_some()
                        && let Some(m) = s.minutes.get_mut(&sym)
                    {
                        m.add(&tick);
                    }
                    let tick_json = tick.to_json();
                    Self::push_tick_locked(&mut s, &sym, tick).then_some(tick_json)
                })
            } else {
                None
            };

            (quote_payload, maybe_tick)
        };

        let _ = self.tx.send(SchwabEvent::Quote {
            symbol: sym.clone(),
            payload: quote_ev,
        });
        if let Some(tick) = tick_ev {
            let _ = self.tx.send(SchwabEvent::Tick { symbol: sym, tick });
        }
    }

    fn apply_book_item(&self, item: &Value, is_nasdaq: bool, frame_ts: Option<i64>, now: Instant) {
        let Some((sym, snap)) = parse_book_content(item, is_nasdaq, frame_ts, now) else {
            return;
        };
        let (venues, time_ms) = {
            let mut s = self.lock();
            if !s.books.contains_key(&sym)
                && s.books.len() >= MAX_CACHED_QUOTES
                && let Some(oldest) = s
                    .books
                    .iter()
                    .min_by_key(|(_, b)| {
                        [b.nasdaq.as_ref(), b.nyse.as_ref()]
                            .into_iter()
                            .flatten()
                            .map(|sn| sn.updated)
                            .max()
                    })
                    .map(|(k, _)| k.clone())
            {
                s.books.remove(&oldest);
            }
            let entry = s.books.entry(sym.clone()).or_default();
            if is_nasdaq {
                entry.nasdaq = Some(snap);
            } else {
                entry.nyse = Some(snap);
            }
            entry.merged_venues(now)
        };
        let _ = self.tx.send(SchwabEvent::Book {
            symbol: sym,
            venues: venues_to_json(&venues),
            time_ms,
            src: "Schwab Streamer (NASDAQ + NYSE Level 2)".to_string(),
        });
    }

    fn apply_timesale_item(&self, item: &Value, frame_ts: Option<i64>) {
        let Some(sym) = item
            .get("key")
            .or_else(|| item.get("0"))
            .and_then(Value::as_str)
            .map(|s| s.trim().to_ascii_uppercase())
            .filter(|s| !s.is_empty())
        else {
            return;
        };
        let Some(price) = item.get("2").and_then(pos_f64) else {
            return;
        };
        let size = item.get("3").and_then(non_neg_f64).unwrap_or(0.0);
        let time_ms = item
            .get("1")
            .and_then(ms_val)
            .or(frame_ts)
            .unwrap_or_else(|| Utc::now().timestamp_millis());
        let tick_ev = {
            let mut s = self.lock();
            s.heard(&sym, frame_ts);
            s.native_timesale.insert(sym.clone());
            let (bid, ask) = s
                .quotes
                .get(&sym)
                .map(|q| (q.bid, q.ask))
                .unwrap_or((None, None));
            let tick = SchwabTick {
                time: crate::ny_wall(time_ms.div_euclid(1000)),
                time_ms,
                price,
                size,
                side: classify_side(price, bid, ask),
                seq: item.get("4").and_then(ms_val),
            };
            let json = tick.to_json();
            let new = Self::push_tick_locked(&mut s, &sym, tick.clone());
            if new && let Some(m) = s.minutes.get_mut(&sym) {
                m.add(&tick);
            }
            new.then_some(json)
        };
        if let Some(tick) = tick_ev {
            let _ = self.tx.send(SchwabEvent::Tick { symbol: sym, tick });
        }
    }

    fn apply_frame(
        &self,
        text: &str,
        info: &StreamerInfo,
        timesale_disabled: &mut bool,
    ) -> FrameAction {
        let Ok(v) = serde_json::from_str::<Value>(text) else {
            return FrameAction::None;
        };
        let mut action = FrameAction::None;
        let now = Instant::now();

        if let Some(notifies) = v.get("notify").and_then(Value::as_array)
            && !notifies.is_empty()
        {
            action = FrameAction::Activity;
        }

        if let Some(responses) = v.get("response").and_then(Value::as_array) {
            for r in responses {
                let svc = r.get("service").and_then(Value::as_str).unwrap_or("");
                let cmd = r.get("command").and_then(Value::as_str).unwrap_or("");
                let code = r
                    .get("content")
                    .and_then(|c| c.get("code"))
                    .and_then(Value::as_i64)
                    .unwrap_or(-1);
                let msg = r
                    .get("content")
                    .and_then(|c| c.get("msg"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                action = FrameAction::Activity;
                match (svc, cmd) {
                    ("ADMIN", "LOGIN") => {
                        if code == 0 {
                            return FrameAction::LoginOk;
                        }
                        let clean = scrub_msg(msg, info);
                        self.set_status(
                            false,
                            Some(if clean.is_empty() {
                                format!("Schwab Streamer login rejected (code {code})")
                            } else {
                                format!("Schwab Streamer login rejected ({code}): {clean}")
                            }),
                            code == 3,
                        );
                        return FrameAction::LoginFailed;
                    }
                    ("TIMESALE_EQUITY", _) if code != 0 => {
                        *timesale_disabled = true;
                    }
                    _ => {}
                }
            }
        }

        if let Some(data) = v.get("data").and_then(Value::as_array) {
            for block in data {
                let svc = block.get("service").and_then(Value::as_str).unwrap_or("");
                let frame_ts = block.get("timestamp").and_then(ms_val);
                let Some(content) = block.get("content").and_then(Value::as_array) else {
                    continue;
                };
                action = FrameAction::Activity;
                match svc {
                    "LEVELONE_EQUITIES" => {
                        for item in content {
                            self.apply_levelone_item(item, frame_ts, now);
                        }
                    }
                    "NASDAQ_BOOK" => {
                        for item in content {
                            self.apply_book_item(item, true, frame_ts, now);
                        }
                    }
                    "NYSE_BOOK" => {
                        for item in content {
                            self.apply_book_item(item, false, frame_ts, now);
                        }
                    }
                    "TIMESALE_EQUITY" => {
                        for item in content {
                            self.apply_timesale_item(item, frame_ts);
                        }
                    }
                    _ => {}
                }
            }
        }

        action
    }

    fn req_obj(
        req_id: &mut u64,
        info: &StreamerInfo,
        service: &str,
        command: &str,
        parameters: Value,
    ) -> Value {
        let id = *req_id;
        *req_id += 1;
        json!({
            "service": service,
            "requestid": id.to_string(),
            "command": command,
            "SchwabClientCustomerId": info.customer_id.as_str(),
            "SchwabClientCorrelId": info.correl_id.as_str(),
            "parameters": parameters,
        })
    }

    pub fn run_session(&self, info: &StreamerInfo, idle_after: Duration) -> StreamEnd {
        let Ok(req) = info.socket_url.as_str().into_client_request() else {
            self.set_status(false, Some("Invalid Schwab streamer URL".into()), false);
            return StreamEnd::Closed;
        };
        let Some(mut ws) = vendors::ws_open(req, STREAM_CONNECT_WAIT, STREAM_TICK) else {
            return StreamEnd::Closed;
        };

        let mut req_id = 1u64;
        let login = json!({
            "requests": [
                Self::req_obj(
                    &mut req_id,
                    info,
                    "ADMIN",
                    "LOGIN",
                    json!({
                        "Authorization": info.access_token.as_str(),
                        "SchwabClientChannel": info.channel,
                        "SchwabClientFunctionId": info.function_id,
                    }),
                )
            ]
        });
        if ws.send(Message::Text(login.to_string())).is_err() {
            self.set_status(
                false,
                Some("Schwab Streamer login send failed".into()),
                false,
            );
            return StreamEnd::Closed;
        }

        self.begin();
        let mut authed = false;
        let mut timesale_disabled = false;
        let mut sub_l1: BTreeSet<String> = BTreeSet::new();
        let mut sub_book: BTreeSet<String> = BTreeSet::new();
        let mut sub_ts: BTreeSet<String> = BTreeSet::new();
        let mut last_activity = Instant::now();
        let mut last_ping = Instant::now();
        let mut last_wanted = Instant::now();

        loop {
            let (want_l1, want_book) = self.wanted_sets();
            if !want_l1.is_empty() || !want_book.is_empty() {
                last_wanted = Instant::now();
            } else if last_wanted.elapsed() >= idle_after {
                if authed {
                    let logout = json!({
                        "requests": [
                            Self::req_obj(&mut req_id, info, "ADMIN", "LOGOUT", json!({}))
                        ]
                    });
                    let _ = ws.send(Message::Text(logout.to_string()));
                }
                let _ = ws.close(None);
                self.set_status(false, None, false);
                return StreamEnd::Idle;
            }

            if authed {
                let mut requests: Vec<Value> = Vec::new();
                let l1_del: Vec<String> = sub_l1.difference(&want_l1).cloned().collect();
                let l1_add: Vec<String> = want_l1.difference(&sub_l1).cloned().collect();
                if !l1_del.is_empty() {
                    requests.push(Self::req_obj(
                        &mut req_id,
                        info,
                        "LEVELONE_EQUITIES",
                        "UNSUBS",
                        json!({ "keys": l1_del.join(",") }),
                    ));
                    for k in &l1_del {
                        sub_l1.remove(k);
                    }
                }
                if !l1_add.is_empty() {
                    self.lock().gaps.extend(l1_add.iter().cloned());
                    let cmd = if sub_l1.is_empty() { "SUBS" } else { "ADD" };
                    requests.push(Self::req_obj(
                        &mut req_id,
                        info,
                        "LEVELONE_EQUITIES",
                        cmd,
                        json!({ "keys": l1_add.join(","), "fields": LEVELONE_FIELDS }),
                    ));
                    for k in l1_add {
                        sub_l1.insert(k);
                    }
                }

                let book_del: Vec<String> = sub_book.difference(&want_book).cloned().collect();
                let book_add: Vec<String> = want_book.difference(&sub_book).cloned().collect();
                if !book_del.is_empty() {
                    let keys = book_del.join(",");
                    for svc in ["NASDAQ_BOOK", "NYSE_BOOK"] {
                        requests.push(Self::req_obj(
                            &mut req_id,
                            info,
                            svc,
                            "UNSUBS",
                            json!({ "keys": keys }),
                        ));
                    }
                    for k in &book_del {
                        sub_book.remove(k);
                    }
                }
                if !book_add.is_empty() {
                    let cmd = if sub_book.is_empty() { "SUBS" } else { "ADD" };
                    let keys = book_add.join(",");
                    for svc in ["NASDAQ_BOOK", "NYSE_BOOK"] {
                        requests.push(Self::req_obj(
                            &mut req_id,
                            info,
                            svc,
                            cmd,
                            json!({ "keys": keys, "fields": BOOK_FIELDS }),
                        ));
                    }
                    for k in book_add {
                        sub_book.insert(k);
                    }
                }

                if !timesale_disabled {
                    let ts_del: Vec<String> = sub_ts.difference(&want_book).cloned().collect();
                    let ts_add: Vec<String> = want_book.difference(&sub_ts).cloned().collect();
                    if !ts_del.is_empty() {
                        requests.push(Self::req_obj(
                            &mut req_id,
                            info,
                            "TIMESALE_EQUITY",
                            "UNSUBS",
                            json!({ "keys": ts_del.join(",") }),
                        ));
                        for k in &ts_del {
                            sub_ts.remove(k);
                        }
                    }
                    if !ts_add.is_empty() {
                        let cmd = if sub_ts.is_empty() { "SUBS" } else { "ADD" };
                        requests.push(Self::req_obj(
                            &mut req_id,
                            info,
                            "TIMESALE_EQUITY",
                            cmd,
                            json!({ "keys": ts_add.join(","), "fields": TIMESALE_FIELDS }),
                        ));
                        for k in ts_add {
                            sub_ts.insert(k);
                        }
                    }
                }

                if !requests.is_empty() {
                    let body = json!({ "requests": requests });
                    if ws.send(Message::Text(body.to_string())).is_err() {
                        self.set_status(false, None, false);
                        return StreamEnd::Closed;
                    }
                }

                if last_ping.elapsed() >= STREAM_PING {
                    if ws.send(Message::Ping(vec![])).is_err() {
                        self.set_status(false, None, false);
                        return StreamEnd::Closed;
                    }
                    last_ping = Instant::now();
                }
            }

            if last_activity.elapsed() >= STREAM_QUIET {
                let _ = ws.close(None);
                self.set_status(false, None, false);
                return StreamEnd::Closed;
            }

            match ws.read() {
                Ok(Message::Text(t)) => match self.apply_frame(&t, info, &mut timesale_disabled) {
                    FrameAction::LoginOk => {
                        authed = true;
                        last_activity = Instant::now();
                        self.set_status(true, None, false);
                    }
                    FrameAction::LoginFailed => {
                        let _ = ws.close(None);
                        return StreamEnd::AuthFailed;
                    }
                    FrameAction::Activity => {
                        last_activity = Instant::now();
                    }
                    FrameAction::None => {}
                },
                Ok(Message::Ping(p)) => {
                    last_activity = Instant::now();
                    let _ = ws.send(Message::Pong(p));
                }
                Ok(Message::Pong(_)) => {
                    last_activity = Instant::now();
                }
                Ok(Message::Close(_)) => {
                    self.set_status(false, None, false);
                    return StreamEnd::Closed;
                }
                Ok(_) => {}
                Err(tungstenite::Error::Io(e))
                    if e.kind() == ErrorKind::WouldBlock || e.kind() == ErrorKind::TimedOut => {}
                Err(_) => {
                    self.set_status(false, None, false);
                    return StreamEnd::Closed;
                }
            }
        }
    }

    pub fn ensure_running(
        self: &Arc<Self>,
        root: &Path,
        client: schwab::Client,
        lanes: Arc<schwab::market::Lanes>,
    ) {
        if no_streamer() {
            return;
        }
        if self
            .runner_on
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return;
        }
        let stream = Arc::clone(self);
        let root = root.to_path_buf();
        let runner_on = Arc::clone(&self.runner_on);
        let spawned = std::thread::Builder::new()
            .name("schwab-streamer".into())
            .spawn(move || {
                struct ResetOnDrop(Arc<AtomicBool>, Arc<SchwabStream>);
                impl Drop for ResetOnDrop {
                    fn drop(&mut self) {
                        self.1.lock().connected = false;
                        self.0.store(false, Ordering::SeqCst);
                    }
                }
                let _guard = ResetOnDrop(runner_on, Arc::clone(&stream));
                let mut backoff = Duration::from_secs(2);
                loop {
                    let (want_l1, want_book) = stream.wanted_sets();
                    if want_l1.is_empty() && want_book.is_empty() {
                        break;
                    }
                    let now = Utc::now();
                    let Some(tokens) = schwab::keep::tokens(&root) else {
                        stream.set_status(
                            false,
                            Some("Schwab is signed out: sign in on Setup".into()),
                            true,
                        );
                        break;
                    };
                    if now >= tokens.refresh_until {
                        stream.set_status(
                            false,
                            Some(
                                "Schwab's weekly sign-in has ended: sign in again on Setup".into(),
                            ),
                            true,
                        );
                        break;
                    }
                    if tokens.access_until - now < schwab::auth::DUE {
                        let _ = schwab::auth::renew(&root, &client, now);
                        match schwab::keep::tokens(&root) {
                            Some(fresh) if fresh.refresh_until > Utc::now() => {}
                            _ => {
                                stream.set_status(
                                    false,
                                    Some(
                                        "Schwab's weekly sign-in has ended: sign in again on Setup"
                                            .into(),
                                    ),
                                    true,
                                );
                                break;
                            }
                        }
                    }

                    let cached = {
                        let g = stream.cached_info.lock().unwrap_or_else(|e| e.into_inner());
                        g.as_ref()
                            .filter(|(at, _)| at.elapsed() < INFO_CACHE_TTL)
                            .and_then(|(_, prefs)| prefs.with_current_token(&root, Utc::now()).ok())
                    };
                    let info = match cached {
                        Some(info) => info,
                        None => {
                            match streamer::fetch_streamer_info(&root, &client, &lanes, Utc::now())
                            {
                                Ok(info) => {
                                    *stream.cached_info.lock().unwrap_or_else(|e| e.into_inner()) =
                                        Some((Instant::now(), info.prefs()));
                                    info
                                }
                                Err(p) => {
                                    let signed_out = p.signed_out();
                                    stream.set_status(false, Some(p.words()), signed_out);
                                    if signed_out {
                                        break;
                                    }
                                    std::thread::sleep(backoff);
                                    backoff = (backoff * 2).min(Duration::from_secs(30));
                                    continue;
                                }
                            }
                        }
                    };

                    let started = Instant::now();
                    let end = stream.run_session(&info, IDLE_AFTER);
                    match end {
                        StreamEnd::Idle => break,
                        StreamEnd::AuthFailed => {
                            *stream.cached_info.lock().unwrap_or_else(|e| e.into_inner()) = None;
                            std::thread::sleep(backoff);
                            backoff = (backoff * 2).min(Duration::from_secs(30));
                        }
                        StreamEnd::Closed => {
                            if started.elapsed() >= Duration::from_secs(10) {
                                backoff = Duration::from_secs(2);
                            }
                            std::thread::sleep(backoff);
                            backoff = (backoff * 2).min(Duration::from_secs(30));
                        }
                    }
                }
            });
        if spawned.is_err() {
            self.runner_on.store(false, Ordering::SeqCst);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    fn test_info(socket_url: String) -> StreamerInfo {
        StreamerInfo::from_test_parts(
            socket_url,
            "CUST-SECRET-1",
            "CORREL-SECRET-1",
            "N9",
            "APIAPP",
            "RAW-ACCESS-TOKEN-1",
            Utc::now() + chrono::Duration::minutes(25),
        )
    }

    fn quote_frame(sym: &str, at: i64, last: f64, volume: f64) -> Value {
        json!({"data": [{"service": "LEVELONE_EQUITIES", "timestamp": at, "content": [{
            "key": sym, "1": 5.00, "2": 5.01, "3": last, "8": volume, "9": 100.0,
            "34": at, "35": at - 500}]}]})
    }

    fn sale_frame(sym: &str, at: i64, price: f64, size: f64) -> Value {
        json!({"data": [{"service": "TIMESALE_EQUITY", "timestamp": at, "content": [{
            "key": sym, "1": at, "2": price, "3": size}]}]})
    }

    fn listed(s: &SchwabStream, syms: &[&str]) {
        s.want_listed(&syms.iter().map(|s| s.to_string()).collect::<Vec<_>>());
    }

    fn keys(all: &BTreeSet<String>) -> Vec<&str> {
        all.iter().map(String::as_str).collect()
    }

    #[test]
    fn listed_stocks_keep_their_books_and_push_out_none_of_a_screens() {
        let s = SchwabStream::default();
        listed(&s, &["LLA", "LLB", "LLC"]);
        let (l1, book) = s.wanted_sets();
        assert_eq!(keys(&book), ["LLA", "LLB", "LLC"]);
        assert_eq!(keys(&l1), ["LLA", "LLB", "LLC"]);
        // As many books as there is room for, all on a screen.
        let screens: Vec<String> = (0..MAX_BOOK_SYMS).map(|i| format!("S{i}")).collect();
        for sym in &screens {
            s.want(sym, true);
        }
        listed(&s, &["LLA", "LLB", "LLC"]);
        let (l1, book) = s.wanted_sets();
        assert_eq!(keys(&book), screens);
        assert!(["LLA", "LLB", "LLC"].iter().all(|l| l1.contains(*l)));
        // One screen less makes room for one of them, and an empty list asks for nothing.
        s.lock().want_book.remove("S0");
        assert!(s.wanted_sets().1.contains("LLA"));
        listed(&s, &[]);
        assert!(s.wanted_sets().1.iter().all(|b| b.starts_with('S')));
    }

    #[test]
    fn a_stock_that_lost_its_trades_is_counted_by_its_quotes_again() {
        let s = SchwabStream::default();
        let t = 1_765_000_000_000_i64;
        listed(&s, &["LLA"]);
        s.feed(&quote_frame("LLA", t, 5.01, 10_000.0));
        s.feed(&sale_frame("LLA", t + 1_000, 5.01, 300.0));
        // While its trades are sent, its quote's volume is not counted a second time.
        s.feed(&quote_frame("LLA", t + 1_000, 5.01, 10_300.0));
        assert_eq!(s.last_minute("LLA", t + 2_000).unwrap().0.all, 300.0);
        // It loses its place and comes back: no trades are sent any more, only quotes.
        listed(&s, &[]);
        s.wanted_sets();
        assert!(!s.lock().native_timesale.contains("LLA"));
        listed(&s, &["LLA"]);
        s.feed(&quote_frame("LLA", t + 3_000, 5.01, 10_300.0));
        s.feed(&quote_frame("LLA", t + 4_000, 5.01, 10_700.0));
        assert_eq!(s.last_minute("LLA", t + 5_000).unwrap().0.all, 400.0);
    }

    #[test]
    fn a_listed_stocks_minute_rolls_and_says_how_long_it_was_heard() {
        let s = SchwabStream::default();
        let t = 1_765_000_000_000_i64;
        listed(&s, &["LLA"]);
        assert_eq!(s.last_minute("LLA", t), None);
        s.feed(&quote_frame("LLA", t, 5.00, 10_000.0));
        s.feed(&quote_frame("LLA", t + 1_000, 5.01, 10_600.0));
        s.feed(&quote_frame("LLA", t + 2_000, 5.00, 11_000.0));
        let (sum, heard) = s.last_minute("LLA", t + 10_000).unwrap();
        assert_eq!((sum.all, sum.at_ask, heard), (1_000.0, 600.0, 10));
        // A minute after the first of them only the second is left, then none.
        let (sum, heard) = s.last_minute("LLA", t + 60_500).unwrap();
        assert_eq!((sum.all, sum.at_ask, heard), (400.0, 0.0, 60));
        assert_eq!(s.last_minute("LLA", t + 62_000).unwrap().0.all, 0.0);
        // More trades than the tape keeps are all in the sum, a second in one number.
        for i in 0..500 {
            let at = t + 70_000 + i * 10;
            s.feed(&quote_frame("LLA", at, 5.01, 11_000.0 + (i + 1) as f64));
        }
        let (sum, _) = s.last_minute("LLA", t + 80_000).unwrap();
        assert_eq!((sum.all, sum.at_ask), (500.0, 500.0));
        assert!(s.lock().minutes["LLA"].secs.len() <= 61);
        // One nobody asks for is not counted.
        s.feed(&quote_frame("OTHER", t, 5.0, 100.0));
        assert_eq!(s.last_minute("OTHER", t + 1_000), None);
    }

    #[test]
    fn a_minute_has_every_trade_once_and_none_from_before() {
        let s = SchwabStream::default();
        let t = 1_765_000_000_000_i64;
        listed(&s, &["LLA", "LLB"]);
        let sale = |number: i64| {
            let mut f = sale_frame("LLA", t + 1_000, 5.01, 100.0);
            f["data"][0]["content"][0]["4"] = json!(number);
            s.feed(&f);
        };
        s.feed(&quote_frame("LLA", t, 5.01, 10_000.0));
        // Two alike but for their number are two. The same one sent again is one.
        for number in [7, 8, 8] {
            sale(number);
        }
        assert_eq!(s.last_minute("LLA", t + 2_000).unwrap().0.all, 200.0);
        assert_eq!(s.recent_ticks("LLA").len(), 3);
        // By its quotes: what the day's volume grew by. The last trade told with the first quote
        // may be an old one.
        let mut first = quote_frame("LLB", t, 5.01, 10_000.0);
        first["data"][0]["content"][0]["35"] = json!(t);
        s.feed(&first);
        assert_eq!(s.last_minute("LLB", t + 1_000).unwrap().0.all, 0.0);
        for volume in [10_100.0, 10_200.0] {
            s.feed(&quote_frame("LLB", t + 1_000, 5.01, volume));
        }
        assert_eq!(s.last_minute("LLB", t + 2_000).unwrap().0.all, 200.0);
    }

    #[test]
    fn levelone_delta_merge_preserves_fields_and_synthesizes_tape_ticks() {
        let s = SchwabStream::default();
        let info = test_info("ws://127.0.0.1:9".into());
        let mut ts_off = false;
        let mut rx = s.subscribe();

        let snap = json!({
            "data": [{
                "service": "LEVELONE_EQUITIES",
                "timestamp": 1_765_000_000_000_i64,
                "content": [{
                    "key": "AAPL",
                    "1": 225.10,
                    "2": 225.12,
                    "3": 225.11,
                    "4": 300.0,
                    "5": 200.0,
                    "8": 10_000.0,
                    "9": 50.0,
                    "10": 226.0,
                    "11": 224.0,
                    "12": 224.50,
                    "17": 224.80,
                    "18": 0.61,
                    "29": 225.11,
                    "34": 1_765_000_000_000_i64,
                    "35": 1_765_000_000_000_i64
                }]
            }]
        });
        s.apply_frame(&snap.to_string(), &info, &mut ts_off);

        let delta = json!({
            "data": [{
                "service": "LEVELONE_EQUITIES",
                "timestamp": 1_765_000_001_000_i64,
                "content": [{
                    "key": "AAPL",
                    "3": 225.12,
                    "8": 10_400.0,
                    "35": 1_765_000_001_000_i64
                }]
            }]
        });
        s.apply_frame(&delta.to_string(), &info, &mut ts_off);

        let q = s.live_quote("AAPL", Duration::from_secs(10)).unwrap();
        assert_eq!(q["last"], 225.12);
        assert_eq!(q["bid"], 225.10);
        assert_eq!(q["ask"], 225.12);
        assert_eq!(q["high"], 226.0);
        assert_eq!(q["low"], 224.0);
        assert_eq!(q["close"], 224.50);
        assert_eq!(q["prev_close"], 224.50);
        assert_eq!(q["volume"], 10_400.0);
        assert!(q["change_pct"].as_f64().unwrap() > 0.2);

        let ticks = s.recent_ticks("AAPL");
        assert_eq!(ticks.len(), 2);
        assert_eq!(ticks[0]["price"], 225.12);
        assert_eq!(ticks[0]["size"], 400.0);
        assert_eq!(ticks[0]["side"], "BUY");
        assert_eq!(ticks[1]["price"], 225.11);
        assert_eq!(ticks[1]["size"], 50.0);

        let mut saw_quote = false;
        let mut saw_tick = false;
        while let Ok(ev) = rx.try_recv() {
            match ev {
                SchwabEvent::Quote { symbol, .. } if symbol == "AAPL" => saw_quote = true,
                SchwabEvent::Tick { symbol, .. } if symbol == "AAPL" => saw_tick = true,
                _ => {}
            }
        }
        assert!(saw_quote && saw_tick);
    }

    #[test]
    fn nasdaq_and_nyse_books_parse_mpids_and_replace_independently() {
        let s = SchwabStream::default();
        let info = test_info("ws://127.0.0.1:9".into());
        let mut ts_off = false;

        let nq = json!({
            "data": [{
                "service": "NASDAQ_BOOK",
                "timestamp": 1_765_000_010_000_i64,
                "content": [{
                    "key": "MSFT",
                    "1": 1_765_000_010_100_i64,
                    "2": [
                        { "0": 441.50, "1": 500, "2": 2, "3": [{ "0": "NSDQ", "1": 300 }, { "0": "ARCA", "1": 200 }] }
                    ],
                    "3": [
                        { "0": 441.55, "1": 400, "2": 1 }
                    ]
                }]
            }]
        });
        let ny = json!({
            "data": [{
                "service": "NYSE_BOOK",
                "timestamp": 1_765_000_011_000_i64,
                "content": [{
                    "key": "MSFT",
                    "1": 1_765_000_011_200_i64,
                    "2": [{ "0": 441.48, "1": 600, "2": 3 }],
                    "3": [{ "0": 441.56, "1": 700, "2": 2 }]
                }]
            }]
        });
        s.apply_frame(&nq.to_string(), &info, &mut ts_off);
        s.apply_frame(&ny.to_string(), &info, &mut ts_off);

        let (venues, t_ms, src) = s.live_book("MSFT").unwrap();
        assert_eq!(t_ms, Some(1_765_000_011_200_i64));
        assert!(src.contains("Schwab Streamer"));
        let list = venues.as_array().unwrap();
        assert!(
            list.iter()
                .any(|v| v["exchange"] == "NSDQ" && v["bids"][0]["size"] == 300.0)
        );
        assert!(
            list.iter()
                .any(|v| v["exchange"] == "ARCA" && v["bids"][0]["size"] == 200.0)
        );
        assert!(
            list.iter()
                .any(|v| v["exchange"] == "NASDAQ" && v["asks"][0]["size"] == 400.0)
        );
        assert!(
            list.iter()
                .any(|v| v["exchange"] == "NYSE" && v["bids"][0]["size"] == 600.0)
        );

        // Replacing NASDAQ_BOOK leaves NYSE_BOOK intact.
        let nq2 = json!({
            "data": [{
                "service": "NASDAQ_BOOK",
                "timestamp": 1_765_000_012_000_i64,
                "content": [{
                    "key": "MSFT",
                    "1": 1_765_000_012_000_i64,
                    "2": [{ "0": 441.51, "1": 100, "2": 1 }],
                    "3": []
                }]
            }]
        });
        s.apply_frame(&nq2.to_string(), &info, &mut ts_off);
        let (venues2, _, _) = s.live_book("MSFT").unwrap();
        let list2 = venues2.as_array().unwrap();
        assert!(!list2.iter().any(|v| v["exchange"] == "NSDQ"));
        assert!(
            list2
                .iter()
                .any(|v| v["exchange"] == "NASDAQ" && v["bids"][0]["price"] == 441.51)
        );
        assert!(
            list2
                .iter()
                .any(|v| v["exchange"] == "NYSE" && v["bids"][0]["size"] == 600.0)
        );
    }

    #[test]
    fn mock_ws_login_subs_timesale_fallback_and_idle_logout() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let seen_requests = Arc::new(Mutex::new(Vec::<Value>::new()));
        let seen_clone = Arc::clone(&seen_requests);

        let server = std::thread::spawn(move || {
            let (tcp, _) = listener.accept().unwrap();
            let _ = tcp.set_read_timeout(Some(Duration::from_secs(5)));
            let mut ws = tungstenite::accept(tcp).unwrap();

            // 1. Expect ADMIN LOGIN with raw token (no "Bearer ").
            let msg = ws.read().unwrap().into_text().unwrap();
            let v: Value = serde_json::from_str(&msg).unwrap();
            seen_clone.lock().unwrap().push(v.clone());
            let login_auth = v["requests"][0]["parameters"]["Authorization"]
                .as_str()
                .unwrap();
            assert_eq!(login_auth, "RAW-ACCESS-TOKEN-1");
            assert!(!login_auth.starts_with("Bearer "));

            let ok_login = json!({
                "response": [{
                    "service": "ADMIN",
                    "requestid": "1",
                    "command": "LOGIN",
                    "content": { "code": 0, "msg": "server=s1" }
                }]
            });
            ws.send(Message::Text(ok_login.to_string())).unwrap();

            // 2. Expect SUBS batch for L1, NASDAQ_BOOK, NYSE_BOOK, TIMESALE_EQUITY.
            let sub_msg = ws.read().unwrap().into_text().unwrap();
            let sub_v: Value = serde_json::from_str(&sub_msg).unwrap();
            seen_clone.lock().unwrap().push(sub_v);

            // Simulate TIMESALE_EQUITY returning error 11 (non-fatal).
            let ts_err = json!({
                "response": [{
                    "service": "TIMESALE_EQUITY",
                    "command": "SUBS",
                    "content": { "code": 11, "msg": "service not available" }
                }]
            });
            ws.send(Message::Text(ts_err.to_string())).unwrap();

            // Push L1 + NASDAQ_BOOK live data.
            let data = json!({
                "data": [
                    {
                        "service": "LEVELONE_EQUITIES",
                        "timestamp": 1_765_000_020_000_i64,
                        "content": [{ "key": "SPY", "1": 600.10, "2": 600.11, "3": 600.11, "8": 5000, "9": 100, "34": 1_765_000_020_000_i64, "35": 1_765_000_020_000_i64 }]
                    },
                    {
                        "service": "NASDAQ_BOOK",
                        "timestamp": 1_765_000_020_000_i64,
                        "content": [{ "key": "SPY", "1": 1_765_000_020_000_i64, "2": [{ "0": 600.10, "1": 900, "2": 2 }], "3": [{ "0": 600.11, "1": 800, "2": 2 }] }]
                    }
                ]
            });
            ws.send(Message::Text(data.to_string())).unwrap();

            // Wait for UNSUBS and LOGOUT after test clears wanted.
            for _ in 0..4 {
                match ws.read() {
                    Ok(Message::Text(t)) => {
                        if let Ok(req_v) = serde_json::from_str::<Value>(&t) {
                            let is_logout = req_v["requests"]
                                .as_array()
                                .is_some_and(|arr| arr.iter().any(|r| r["command"] == "LOGOUT"));
                            seen_clone.lock().unwrap().push(req_v);
                            if is_logout {
                                break;
                            }
                        }
                    }
                    _ => break,
                }
            }
        });

        let stream = Arc::new(SchwabStream::default());
        stream.want("SPY", true);
        let mut rx = stream.subscribe();
        let stream_bg = Arc::clone(&stream);
        let info = test_info(format!("ws://{addr}/ws"));
        let client =
            std::thread::spawn(move || stream_bg.run_session(&info, Duration::from_millis(200)));

        let mut got_quote = false;
        let mut got_book = false;
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline && !(got_quote && got_book) {
            match rx.try_recv() {
                Ok(SchwabEvent::Quote { symbol, .. }) if symbol == "SPY" => got_quote = true,
                Ok(SchwabEvent::Book { symbol, .. }) if symbol == "SPY" => got_book = true,
                _ => std::thread::sleep(Duration::from_millis(10)),
            }
        }
        assert!(got_quote, "expected live SPY quote");
        assert!(got_book, "expected live SPY book");
        assert!(stream.connected());
        assert_eq!(
            stream.live_quote("SPY", Duration::from_secs(5)).unwrap()["last"],
            600.11
        );
        assert!(stream.live_book("SPY").is_some());

        // Clear wanted entries so idle_after triggers clean LOGOUT.
        {
            let mut st = stream.lock();
            st.want_l1.clear();
            st.want_book.clear();
        }
        assert_eq!(client.join().unwrap(), StreamEnd::Idle);
        server.join().unwrap();

        let sent = seen_requests.lock().unwrap();
        let sub_services: Vec<&str> = sent[1]["requests"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|r| r["service"].as_str())
            .collect();
        assert_eq!(
            sub_services,
            vec![
                "LEVELONE_EQUITIES",
                "NASDAQ_BOOK",
                "NYSE_BOOK",
                "TIMESALE_EQUITY"
            ]
        );
        assert!(sent.iter().any(|v| {
            v["requests"]
                .as_array()
                .is_some_and(|arr| arr.iter().any(|r| r["command"] == "LOGOUT"))
        }));
    }
}
