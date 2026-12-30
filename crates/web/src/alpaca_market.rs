use std::collections::{BTreeSet, HashMap, VecDeque};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use alerts::Messenger;
use axum::Json;
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use chrono::{DateTime, NaiveTime, Utc};
use engine::{OrderPort, calendar};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::broadcast;
use tungstenite::Message;
use tungstenite::client::IntoClientRequest as _;

use crate::haltlines::{BandAsks, Lines};
use crate::kept::Kept;
use crate::vendors::{self, Alpaca};
use crate::{Answer, ApiError, App, Inner};

const INTRADAY_KEEP: Duration = Duration::from_secs(5);
const DAY_KEEP: Duration = Duration::from_secs(300);
const QUOTE_KEEP: Duration = Duration::from_secs(1);
/// How long an order's check waits for each of Alpaca's feeds, so that a feed that hangs does not
/// outlast a LIVE confirm: the overnight feed has the day's behind it, and that one Schwab's.
const NIGHT_WITHIN: Duration = Duration::from_secs(3);
pub(crate) const DAY_WITHIN: Duration = Duration::from_secs(10);
const TRADES_KEEP: Duration = Duration::from_secs(5);
const KEPT_MAX: usize = 128;
const SIP_RETRY_AFTER: Duration = Duration::from_secs(3600);
/// How long after that the stream still waits: another request may be refused the full feed first.
const SIP_SETTLES: Duration = Duration::from_secs(60);

const WANT_FOR: Duration = Duration::from_secs(60);
const STREAM_FRESH: Duration = Duration::from_secs(15);
const STREAM_QUOTES_MAX: usize = 400;
const STREAM_RECENT_TRADES_MAX: usize = 1000;
const STREAM_RECENT_SYMS_MAX: usize = 30;
const STREAM_BROADCAST_CAP: usize = 512;
const IEX_STREAM_LIMIT: usize = 30;
const STREAM_CONNECT_WAIT: Duration = Duration::from_secs(10);
const STREAM_TICK: Duration = Duration::from_millis(250);
/// A connection with nothing heard for so long, answers to pings included, is dead.
const STREAM_QUIET: Duration = Duration::from_secs(45);
const STREAM_IDLE_QUIT: Duration = Duration::from_secs(65);
/// How long a chart's stock may be without live prices before its line is ended. The chart then asks
/// for its prices until it is opened anew, so a break and the reconnect after it are waited out.
const LINE_DOWN: Duration = Duration::from_secs(20);
/// The same with the connection open: the stock was left out. Past the wait for the bands' answer.
const LINE_LEFT_OUT: Duration = Duration::from_secs(8);
/// The small feed's plan has 200 requests a minute, the stops' own reads among them: all the
/// screens' quotes together ask at most once in this time.
const SCREENS_EVERY: Duration = Duration::from_millis(600);
const MAX_BAR_PAGES: usize = 5;
const MAX_TRADE_PAGES: usize = 3;
pub(crate) const TRADES_RECENT_MAX: usize = 10_000;
const QUOTE_SYMBOLS_MAX: usize = 50;

pub const PAIRS: &[(&str, &str)] = &[
    ("1m", "1 D"),
    ("1m", "5 D"),
    ("5m", "1 D"),
    ("5m", "5 D"),
    ("5m", "1 M"),
    ("15m", "5 D"),
    ("15m", "1 M"),
    ("1d", "1 M"),
    ("1d", "3 M"),
    ("1d", "6 M"),
    ("1d", "1 Y"),
    ("1d", "5 Y"),
];

pub fn offers() -> Vec<Value> {
    PAIRS
        .iter()
        .map(|(size, span)| json!({"size": size, "span": span}))
        .collect()
}

pub type TradesPageFn = Arc<
    dyn Fn(
            &str,
            DateTime<Utc>,
            DateTime<Utc>,
            &'static str,
            Option<&str>,
        ) -> Result<(Vec<u8>, Option<String>), String>
        + Send
        + Sync,
>;

pub type SnapshotsFn =
    Arc<dyn Fn(&[String], &'static str) -> Result<Vec<u8>, String> + Send + Sync>;

pub struct MState {
    sip_denied: Arc<Mutex<Option<Instant>>>,
    kept: Kept,
    /// The lists of stocks the screens ask quotes for, and when each was last asked.
    screens: Mutex<HashMap<String, Instant>>,
    stream: Arc<AlpacaStockStream>,
    runner_on: Arc<AtomicBool>,
    trades_page: Mutex<Option<TradesPageFn>>,
    snapshots: Mutex<Option<SnapshotsFn>>,
}

impl Default for MState {
    fn default() -> Self {
        Self {
            sip_denied: Arc::new(Mutex::new(None)),
            kept: Kept::default(),
            screens: Mutex::default(),
            stream: Arc::new(AlpacaStockStream::default()),
            runner_on: Arc::new(AtomicBool::new(false)),
            trades_page: Mutex::new(None),
            snapshots: Mutex::new(None),
        }
    }
}

impl MState {
    fn try_sip_lock(lock: &Mutex<Option<Instant>>) -> bool {
        let mut g = lock.lock().expect("alpaca market");
        match *g {
            Some(at) if at.elapsed() < SIP_RETRY_AFTER => false,
            _ => {
                *g = None;
                true
            }
        }
    }

    pub fn try_sip(&self) -> bool {
        Self::try_sip_lock(&self.sip_denied)
    }

    pub fn note_sip_denied(&self) {
        *self.sip_denied.lock().expect("alpaca market") = Some(Instant::now());
    }

    pub fn clear_sip_denied(&self) {
        *self.sip_denied.lock().expect("alpaca market") = None;
    }

    fn feed_now(lock: &Mutex<Option<Instant>>) -> &'static str {
        match *lock.lock().expect("alpaca market") {
            Some(at) if at.elapsed() < SIP_RETRY_AFTER => "iex",
            _ => "sip",
        }
    }

    pub fn active_feed(&self) -> &'static str {
        Self::feed_now(&self.sip_denied)
    }

    /// Whether a stream on the small feed should end, so the next one asks for the full feed.
    fn full_is_due(lock: &Mutex<Option<Instant>>, since: &mut Option<Instant>) -> bool {
        if Self::feed_now(lock) == "iex" {
            *since = None;
            return false;
        }
        since.get_or_insert_with(Instant::now).elapsed() >= SIP_SETTLES
    }

    pub fn stream_connected(&self) -> bool {
        self.stream.connected()
    }

    pub(crate) fn subscribe_stream(&self) -> broadcast::Receiver<StreamTick> {
        self.stream.subscribe()
    }

    pub fn use_trades_page(&self, f: TradesPageFn) {
        *self.trades_page.lock().expect("alpaca") = Some(f);
    }

    fn custom_trades_page(&self) -> Option<TradesPageFn> {
        self.trades_page.lock().expect("alpaca").clone()
    }

    pub fn use_snapshots(&self, f: SnapshotsFn) {
        *self.snapshots.lock().expect("alpaca") = Some(f);
    }

    fn custom_snapshots(&self) -> Option<SnapshotsFn> {
        self.snapshots.lock().expect("alpaca").clone()
    }

    fn keep(&self, key: String, v: Value) {
        self.kept.put(key, v, DAY_KEEP, Some(KEPT_MAX));
    }

    /// How long an answer is kept for a screen that asks for these stocks: longer the more lists
    /// are asked for.
    fn screen_keep(&self, list: &str) -> Duration {
        let mut s = self.screens.lock().expect("alpaca market");
        s.retain(|_, at| at.elapsed() < Duration::from_secs(10));
        s.insert(list.to_string(), Instant::now());
        if self.active_feed() == "sip" {
            return QUOTE_KEEP;
        }
        QUOTE_KEEP.max(SCREENS_EVERY * s.len() as u32)
    }

    pub(crate) fn lines(&self) -> &Lines {
        &self.stream.lines
    }

    /// The feed the stream is on, and the stocks whose trades arrive on it now.
    pub(crate) fn carried(&self) -> (&'static str, BTreeSet<String>) {
        let s = self.stream.lock();
        (s.feed.unwrap_or("iex"), s.carried.clone())
    }

    /// Only the full feed has the official bands: the small one is not opened for them.
    pub(crate) fn want_bands(&self, syms: &[String], root: &Path) {
        self.stream.want_bands(syms);
        if self.active_feed() == "sip" && !syms.is_empty() {
            self.run_stream(root);
        }
    }

    pub(crate) fn stream_for_tests(
        &self,
        feed: Option<&'static str>,
        frame: &Value,
        hear: impl Fn(),
    ) {
        if self.stream.connected() != feed.is_some() {
            self.stream.set_connected(feed.is_some(), feed);
        }
        let Some(feed) = feed else { return };
        let syms = frame.as_array().into_iter().flatten();
        let syms = syms.filter_map(|m| m["S"].as_str().map(str::to_string));
        self.stream.lock().carried.extend(syms);
        hear();
        self.stream
            .apply_frame(&frame.to_string(), STREAM_QUOTES_MAX, feed);
        hear();
    }

    /// The stocks whose live prices are asked for now.
    pub fn live_wanted(&self) -> BTreeSet<String> {
        self.stream.wanted()
    }

    pub(crate) fn want_stream(&self, syms: &[String], root: &Path) {
        self.stream.want(syms);
        self.run_stream(root);
    }

    /// The same for a stock on an open chart.
    fn want_chart(&self, sym: &str, root: &Path) {
        self.stream.put_first(sym);
        self.want_stream(&[sym.to_string()], root);
    }

    pub(crate) fn set_held(&self, held: BTreeSet<String>) {
        self.stream.set_held(held);
    }

    fn run_stream(&self, root: &Path) {
        if Alpaca::stream_stock_address("iex").starts_with("ws://127.0.0.1") {
            return;
        }
        if self
            .runner_on
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return;
        }
        let stream = Arc::clone(&self.stream);
        let runner_on = Arc::clone(&self.runner_on);
        let sip_denied = Arc::clone(&self.sip_denied);
        let root_buf: PathBuf = root.to_path_buf();
        std::thread::Builder::new()
            .name("alpaca-stock-stream".into())
            .spawn(move || {
                struct ResetOnDrop(Arc<AtomicBool>, Arc<AlpacaStockStream>);
                impl Drop for ResetOnDrop {
                    fn drop(&mut self) {
                        self.1.set_connected(false, None);
                        self.0.store(false, Ordering::SeqCst);
                    }
                }
                let _guard = ResetOnDrop(runner_on, Arc::clone(&stream));
                let mut idle_since: Option<Instant> = None;
                loop {
                    if stream.wanted().is_empty() {
                        let start = *idle_since.get_or_insert_with(Instant::now);
                        if start.elapsed() >= STREAM_IDLE_QUIT {
                            break;
                        }
                    } else {
                        idle_since = None;
                    }
                    let Ok(env) = station_core::Env::load(&root_buf) else {
                        std::thread::sleep(Duration::from_secs(2));
                        continue;
                    };
                    let Some(client) = Alpaca::market_from_env(&env) else {
                        break;
                    };
                    let use_feed = if Self::try_sip_lock(&sip_denied) {
                        "sip"
                    } else {
                        "iex"
                    };
                    let url = Alpaca::stream_stock_address(use_feed);
                    let (id, sec) = client.stream_keys();
                    let mut since = None;
                    let over = || use_feed == "iex" && Self::full_is_due(&sip_denied, &mut since);
                    let idle = Duration::from_secs(10);
                    let end = stream.run_session(&url, id, sec, use_feed, idle, over);
                    match end {
                        StreamEnd::Idle => break,
                        StreamEnd::DowngradeIex => {
                            *sip_denied.lock().expect("alpaca market") = Some(Instant::now());
                            std::thread::sleep(Duration::from_millis(250));
                        }
                        StreamEnd::Refused => {
                            std::thread::sleep(Duration::from_secs(30));
                        }
                        StreamEnd::Closed => {
                            std::thread::sleep(Duration::from_secs(3));
                        }
                    }
                }
            })
            .ok();
    }
}

#[derive(Clone, Debug, Default)]
struct LiveQuote {
    last: Option<f64>,
    bid: Option<f64>,
    ask: Option<f64>,
    bid_size: Option<f64>,
    ask_size: Option<f64>,
    trade_ms: Option<i64>,
    updated: Option<Instant>,
}

#[derive(Clone, Debug)]
pub(crate) struct StreamTick {
    pub symbol: String,
    pub last: Option<f64>,
    pub size: Option<f64>,
    pub bid: Option<f64>,
    pub ask: Option<f64>,
    pub trade_ms: Option<i64>,
    pub feed: &'static str,
}

#[derive(Default)]
struct StreamState {
    want: HashMap<String, Instant>,
    /// Of those wanted, the ones on open charts are carried before the others.
    first: HashMap<String, Instant>,
    /// And so are these, as the ticket last read what is held.
    held: BTreeSet<String>,
    quotes: HashMap<String, LiveQuote>,
    recent_trades: HashMap<String, VecDeque<(i64, f64, f64)>>,
    connected: bool,
    feed: Option<&'static str>,
    want_bands: HashMap<String, Instant>,
    /// Subscribed on the connection open now.
    carried: BTreeSet<String>,
}

pub struct AlpacaStockStream {
    lines: Lines,
    state: Mutex<StreamState>,
    tx: broadcast::Sender<StreamTick>,
    quiet: Duration,
}

impl Default for AlpacaStockStream {
    fn default() -> Self {
        let (tx, _) = broadcast::channel(STREAM_BROADCAST_CAP);
        Self {
            lines: Lines::default(),
            state: Mutex::new(StreamState::default()),
            tx,
            quiet: STREAM_QUIET,
        }
    }
}

/// Whether a chart's stock has been without live prices for too long.
#[derive(Default)]
struct LineWatch {
    down: Option<Instant>,
    left_out: Option<Instant>,
}

impl LineWatch {
    fn over(&mut self, now: Instant, connected: bool, carried: bool) -> bool {
        if carried {
            *self = Self::default();
            return false;
        }
        let down = *self.down.get_or_insert(now);
        self.left_out = connected.then(|| self.left_out.unwrap_or(now));
        now.duration_since(down) >= LINE_DOWN
            || self
                .left_out
                .is_some_and(|t| now.duration_since(t) >= LINE_LEFT_OUT)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StreamEnd {
    Idle,
    DowngradeIex,
    Refused,
    Closed,
}

impl AlpacaStockStream {
    fn lock(&self) -> std::sync::MutexGuard<'_, StreamState> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn want(&self, syms: &[String]) {
        let now = Instant::now();
        let mut s = self.lock();
        for sym in syms {
            let up = sym.trim().to_ascii_uppercase();
            if vendors::alpaca_symbol_ok(&up) {
                s.want.insert(up, now);
            }
        }
    }

    pub fn wanted(&self) -> BTreeSet<String> {
        let mut s = self.lock();
        s.want.retain(|_, at| at.elapsed() < WANT_FOR);
        s.first.retain(|_, at| at.elapsed() < WANT_FOR);
        s.want.keys().cloned().collect()
    }

    fn put_first(&self, sym: &str) {
        self.lock().first.insert(sym.to_string(), Instant::now());
    }

    fn set_held(&self, held: BTreeSet<String>) {
        self.lock().held = held;
    }

    /// As many of the stocks wanted as the small feed carries.
    fn within_limit(&self, want: BTreeSet<String>) -> BTreeSet<String> {
        let s = self.lock();
        let (first, rest): (Vec<_>, Vec<_>) = want
            .into_iter()
            .partition(|x| s.first.contains_key(x) || s.held.contains(x));
        first
            .into_iter()
            .chain(rest)
            .take(IEX_STREAM_LIMIT)
            .collect()
    }

    fn want_bands(&self, syms: &[String]) {
        let now = Instant::now();
        let mut s = self.lock();
        for sym in syms {
            s.want_bands.insert(sym.clone(), now);
        }
    }

    /// The stocks whose official bands are wanted: those asked for, and every one with prices.
    fn bands_wanted(&self) -> BTreeSet<String> {
        let mut s = self.lock();
        s.want_bands.retain(|_, at| at.elapsed() < WANT_FOR);
        s.want.keys().chain(s.want_bands.keys()).cloned().collect()
    }

    pub fn connected(&self) -> bool {
        self.lock().connected
    }

    /// Whether the connection is open, and whether the stock's prices arrive on it.
    fn carries(&self, sym: &str) -> (bool, bool) {
        let s = self.lock();
        (s.connected, s.carried.contains(sym))
    }

    fn set_connected(&self, on: bool, feed: Option<&'static str>) {
        {
            let mut s = self.lock();
            s.connected = on;
            s.feed = if on { feed } else { None };
            s.carried.clear();
            // What a stock last traded at may be long past once it is heard of again.
            s.quotes.clear();
        }
        self.lines.lost(None);
    }

    pub(crate) fn subscribe(&self) -> broadcast::Receiver<StreamTick> {
        self.tx.subscribe()
    }

    pub(crate) fn recent_trades_for(&self, sym: &str) -> Vec<(i64, f64, f64)> {
        let s = self.lock();
        s.recent_trades
            .get(sym)
            .map(|q| q.iter().copied().collect())
            .unwrap_or_default()
    }

    fn live_for(&self, sym: &str) -> Option<(LiveQuote, Option<&'static str>)> {
        let s = self.lock();
        let q = s.quotes.get(sym)?;
        let fresh = q.updated.is_some_and(|at| at.elapsed() < STREAM_FRESH);
        fresh.then(|| (q.clone(), s.feed))
    }

    fn apply_frame(&self, text: &str, max_idle_cap: usize, feed: &'static str) -> FrameOutcome {
        let Ok(v) = serde_json::from_str::<Value>(text) else {
            return FrameOutcome::Ok;
        };
        let Some(arr) = v.as_array() else {
            return FrameOutcome::Ok;
        };
        let mut outcome = FrameOutcome::Ok;
        let now = Instant::now();
        for item in arr {
            let kind = item["T"].as_str().unwrap_or("");
            match kind {
                "success" => {
                    let msg = item["msg"].as_str().unwrap_or("");
                    if msg == "connected" {
                        outcome = FrameOutcome::Connected;
                    } else if msg == "authenticated" {
                        outcome = FrameOutcome::Authenticated;
                    }
                }
                "error" => {
                    let code = item["code"].as_u64().unwrap_or(0);
                    let msg = item["msg"].as_str().unwrap_or("");
                    if code == 405 || code == 403 || vendors::alpaca_sip_denied(msg) {
                        return FrameOutcome::DowngradeIex;
                    }
                    if code == 401 || code == 402 || code == 406 {
                        return FrameOutcome::Refused;
                    }
                }
                "t" => {
                    if let Some(sym) = item["S"].as_str().map(str::to_ascii_uppercase) {
                        let px = item["p"].as_f64().filter(|x| x.is_finite() && *x > 0.0);
                        let sz = item["s"]
                            .as_f64()
                            .filter(|x| x.is_finite() && *x >= 0.0)
                            .unwrap_or(0.0);
                        let ts = item["t"]
                            .as_str()
                            .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
                            .map(|t| t.timestamp_millis());
                        if let Some(price) = px {
                            let ev_ms = ts.unwrap_or_else(|| Utc::now().timestamp_millis());
                            self.lines.alpaca_trade(
                                feed,
                                &sym,
                                ev_ms.div_euclid(1000),
                                price,
                                item,
                            );
                            let tick = {
                                let mut s = self.lock();
                                if !s.quotes.contains_key(&sym) && s.quotes.len() >= max_idle_cap {
                                    let drop_k = s
                                        .quotes
                                        .iter()
                                        .min_by_key(|(_, q)| q.updated)
                                        .map(|(k, _)| k.clone());
                                    if let Some(k) = drop_k {
                                        s.quotes.remove(&k);
                                    }
                                }
                                if !s.recent_trades.contains_key(&sym)
                                    && s.recent_trades.len() >= STREAM_RECENT_SYMS_MAX
                                {
                                    let drop_rt = s
                                        .recent_trades
                                        .iter()
                                        .min_by_key(|(_, q)| q.back().map(|x| x.0).unwrap_or(0))
                                        .map(|(k, _)| k.clone());
                                    if let Some(k) = drop_rt {
                                        s.recent_trades.remove(&k);
                                    }
                                }
                                let rt = s.recent_trades.entry(sym.clone()).or_default();
                                rt.push_back((ev_ms, price, sz));
                                while rt.len() > STREAM_RECENT_TRADES_MAX {
                                    rt.pop_front();
                                }
                                let e = s.quotes.entry(sym.clone()).or_default();
                                e.last = Some(price);
                                if ts.is_some() {
                                    e.trade_ms = ts;
                                }
                                e.updated = Some(now);
                                StreamTick {
                                    symbol: sym,
                                    last: Some(price),
                                    size: Some(sz),
                                    bid: e.bid,
                                    ask: e.ask,
                                    trade_ms: ts.or(Some(ev_ms)),
                                    feed,
                                }
                            };
                            let _ = self.tx.send(tick);
                        }
                    }
                }
                "l" => self.lines.band(item),
                "q" => {
                    if let Some(sym) = item["S"].as_str().map(str::to_ascii_uppercase) {
                        let bp = item["bp"].as_f64().filter(|x| x.is_finite() && *x > 0.0);
                        let ap = item["ap"].as_f64().filter(|x| x.is_finite() && *x > 0.0);
                        let bs = item["bs"].as_f64().filter(|x| x.is_finite() && *x >= 0.0);
                        let asz = item["as"].as_f64().filter(|x| x.is_finite() && *x >= 0.0);
                        if bp.is_some() || ap.is_some() {
                            let tick_opt = {
                                let mut s = self.lock();
                                if !s.quotes.contains_key(&sym) && s.quotes.len() >= max_idle_cap {
                                    let drop_k = s
                                        .quotes
                                        .iter()
                                        .min_by_key(|(_, q)| q.updated)
                                        .map(|(k, _)| k.clone());
                                    if let Some(k) = drop_k {
                                        s.quotes.remove(&k);
                                    }
                                }
                                let e = s.quotes.entry(sym.clone()).or_default();
                                let changed =
                                    (bp.is_some() && bp != e.bid) || (ap.is_some() && ap != e.ask);
                                if bp.is_some() {
                                    e.bid = bp;
                                }
                                if ap.is_some() {
                                    e.ask = ap;
                                }
                                if bs.is_some() {
                                    e.bid_size = bs;
                                }
                                if asz.is_some() {
                                    e.ask_size = asz;
                                }
                                e.updated = Some(now);
                                changed.then_some(StreamTick {
                                    symbol: sym,
                                    last: None,
                                    size: None,
                                    bid: e.bid,
                                    ask: e.ask,
                                    trade_ms: None,
                                    feed,
                                })
                            };
                            if let Some(tick) = tick_opt {
                                let _ = self.tx.send(tick);
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        outcome
    }

    fn run_session(
        &self,
        url: &str,
        key: &str,
        secret: &str,
        feed: &'static str,
        idle_after: Duration,
        mut over: impl FnMut() -> bool,
    ) -> StreamEnd {
        let Ok(req) = url.into_client_request() else {
            return StreamEnd::Closed;
        };
        let Some(mut ws) = vendors::ws_open(req, STREAM_CONNECT_WAIT, STREAM_TICK) else {
            return StreamEnd::Closed;
        };

        let mut authed = false;
        let mut auth_sent = false;
        let mut subscribed: BTreeSet<String> = BTreeSet::new();
        let mut last_ping = Instant::now();
        let mut heard = Instant::now();
        let mut last_wanted = Instant::now();
        let mut asks = BandAsks::new(feed);
        let mut bands: BTreeSet<String> = BTreeSet::new();
        let mut bands_at: Option<Instant> = None;

        loop {
            if over() {
                let _ = ws.close(None);
                self.set_connected(false, None);
                return StreamEnd::Closed;
            }
            if heard.elapsed() >= self.quiet {
                self.set_connected(false, None);
                return StreamEnd::Closed;
            }
            let mut want = self.wanted();
            if feed == "sip" && bands_at.is_none_or(|t| t.elapsed() >= STREAM_TICK) {
                bands = self.bands_wanted();
                bands_at = Some(Instant::now());
            }
            if !want.is_empty() || !bands.is_empty() {
                last_wanted = Instant::now();
            } else if last_wanted.elapsed() >= idle_after {
                let _ = ws.close(None);
                self.set_connected(false, None);
                return StreamEnd::Idle;
            }

            if authed {
                if feed == "iex" && want.len() > IEX_STREAM_LIMIT {
                    want = self.within_limit(want);
                }
                if asks.waiting() {
                    want = subscribed.clone();
                }
                let to_add: Vec<String> = want.difference(&subscribed).cloned().collect();
                let to_del: Vec<String> = subscribed.difference(&want).cloned().collect();
                if !to_del.is_empty() {
                    let msg = json!({"action": "unsubscribe", "trades": to_del, "quotes": to_del});
                    if ws.send(Message::Text(msg.to_string())).is_err() {
                        self.set_connected(false, None);
                        return StreamEnd::Closed;
                    }
                    asks.prices_sent();
                    let mut st = self.lock();
                    for s in &to_del {
                        subscribed.remove(s);
                        st.quotes.remove(s);
                    }
                    st.carried = subscribed.clone();
                }
                if !to_add.is_empty() {
                    let msg = json!({"action": "subscribe", "trades": to_add, "quotes": to_add});
                    if ws.send(Message::Text(msg.to_string())).is_err() {
                        self.set_connected(false, None);
                        return StreamEnd::Closed;
                    }
                    asks.prices_sent();
                    for s in to_add {
                        subscribed.insert(s);
                    }
                    self.lock().carried = subscribed.clone();
                }
                if let Some((msg, gone)) = asks.next(&bands) {
                    if ws.send(Message::Text(msg.to_string())).is_err() {
                        self.set_connected(false, None);
                        return StreamEnd::Closed;
                    }
                    self.lines.lost(Some(&gone));
                }
                if last_ping.elapsed() >= self.quiet * 2 / 3 {
                    if ws.send(Message::Ping(vec![])).is_err() {
                        self.set_connected(false, None);
                        return StreamEnd::Closed;
                    }
                    last_ping = Instant::now();
                }
            }

            let got = ws.read();
            if got.is_ok() {
                heard = Instant::now();
            }
            match got {
                Ok(Message::Text(t)) if asks.refused(&t) => {}
                Ok(Message::Text(t)) => match self.apply_frame(&t, STREAM_QUOTES_MAX, feed) {
                    FrameOutcome::Connected if !auth_sent => {
                        auth_sent = true;
                        let auth = json!({"action": "auth", "key": key, "secret": secret});
                        if ws.send(Message::Text(auth.to_string())).is_err() {
                            self.set_connected(false, None);
                            return StreamEnd::Closed;
                        }
                    }
                    FrameOutcome::Authenticated => {
                        authed = true;
                        self.set_connected(true, Some(feed));
                    }
                    FrameOutcome::DowngradeIex => {
                        let _ = ws.close(None);
                        self.set_connected(false, None);
                        return StreamEnd::DowngradeIex;
                    }
                    FrameOutcome::Refused => {
                        let _ = ws.close(None);
                        self.set_connected(false, None);
                        return StreamEnd::Refused;
                    }
                    _ => {}
                },
                Ok(Message::Ping(p)) => {
                    let _ = ws.send(Message::Pong(p));
                }
                Ok(Message::Close(_)) => {
                    self.set_connected(false, None);
                    return StreamEnd::Closed;
                }
                Ok(_) => {}
                Err(tungstenite::Error::Io(e))
                    if e.kind() == ErrorKind::WouldBlock || e.kind() == ErrorKind::TimedOut => {}
                Err(_) => {
                    self.set_connected(false, None);
                    return StreamEnd::Closed;
                }
            }
        }
    }
}

enum FrameOutcome {
    Ok,
    Connected,
    Authenticated,
    DowngradeIex,
    Refused,
}

fn bar_spec(size: &str, span: &str) -> Option<(&'static str, i64, bool)> {
    if !PAIRS.contains(&(size, span)) {
        return None;
    }
    let (tf, intra) = match size {
        "1m" => ("1Min", true),
        "5m" => ("5Min", true),
        "15m" => ("15Min", true),
        "1d" => ("1Day", false),
        _ => return None,
    };
    let days = match span {
        "1 D" => 5,
        "5 D" => 10,
        "1 M" => 35,
        "3 M" => 100,
        "6 M" => 190,
        "1 Y" => 370,
        "5 Y" => 1830,
        _ => return None,
    };
    Some((tf, days, intra))
}

fn format_bars(raw_bars: &[Value], intra: bool, ext: bool, one_day: bool) -> Vec<Value> {
    struct ParsedBar {
        secs: i64,
        ny_date: chrono::NaiveDate,
        open: f64,
        high: f64,
        low: f64,
        close: f64,
        vol: Option<f64>,
    }

    let mut rows: Vec<ParsedBar> = raw_bars
        .iter()
        .filter_map(|b| {
            let ts = DateTime::parse_from_rfc3339(b["t"].as_str()?)
                .ok()?
                .with_timezone(&Utc);
            let open = b["o"].as_f64().filter(|x| x.is_finite() && *x > 0.0)?;
            let high = b["h"].as_f64().filter(|x| x.is_finite() && *x > 0.0)?;
            let low = b["l"].as_f64().filter(|x| x.is_finite() && *x > 0.0)?;
            let close = b["c"].as_f64().filter(|x| x.is_finite() && *x > 0.0)?;
            let vol = b["v"].as_f64().filter(|x| x.is_finite() && *x >= 0.0);
            let (ny_date, ny_time) = calendar::ny(ts);
            if intra && !ext {
                let rth_start = NaiveTime::from_hms_opt(9, 30, 0)?;
                let rth_end = NaiveTime::from_hms_opt(16, 0, 0)?;
                if ny_time < rth_start || ny_time >= rth_end {
                    return None;
                }
            }
            Some(ParsedBar {
                secs: ts.timestamp(),
                ny_date,
                open,
                high,
                low,
                close,
                vol,
            })
        })
        .collect();

    rows.sort_by_key(|r| r.secs);
    if intra {
        rows.dedup_by_key(|r| r.secs);
    } else {
        rows.reverse();
        rows.dedup_by_key(|r| r.ny_date);
        rows.reverse();
    }

    if intra
        && one_day
        && let Some(last_day) = rows.iter().map(|r| r.ny_date).max()
    {
        rows.retain(|r| r.ny_date == last_day);
    }

    rows.into_iter()
        .map(|b| {
            let time = if intra {
                json!(crate::ny_wall(b.secs))
            } else {
                json!(b.ny_date.to_string())
            };
            let utc = if intra { json!(b.secs) } else { Value::Null };
            json!({
                "time": time,
                "utc": utc,
                "open": b.open,
                "high": b.high,
                "low": b.low,
                "close": b.close,
                "volume": b.vol,
            })
        })
        .collect()
}

fn parse_snapshots(
    raw: &Value,
    symbols: &[String],
    feed: &str,
    read_at: &str,
    stream: Option<&AlpacaStockStream>,
) -> Vec<Value> {
    let mut out = Vec::new();
    let num = |v: &Value| v.as_f64().filter(|x| x.is_finite() && *x > 0.0);
    for sym in symbols {
        let row = raw.get(sym);
        let live = stream.and_then(|s| s.live_for(sym));
        if row.is_none() && live.is_none() {
            continue;
        }
        let r = row.unwrap_or(&Value::Null);
        let mut last = num(&r["latestTrade"]["p"]).or_else(|| num(&r["minuteBar"]["c"]));
        let mut bid = num(&r["latestQuote"]["bp"]);
        let mut ask = num(&r["latestQuote"]["ap"]);
        let mut bid_size = r["latestQuote"]["bs"]
            .as_f64()
            .filter(|x| x.is_finite() && *x >= 0.0);
        let mut ask_size = r["latestQuote"]["as"]
            .as_f64()
            .filter(|x| x.is_finite() && *x >= 0.0);
        let mut trade_ms = r["latestTrade"]["t"]
            .as_str()
            .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
            .map(|t| t.timestamp_millis());
        let quote_ms = r["latestQuote"]["t"]
            .as_str()
            .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
            .map(|t| t.timestamp_millis());
        let mut used_feed = feed;
        if let Some((lq, sfeed)) = live {
            let older = matches!((lq.trade_ms, trade_ms), (Some(mine), Some(read)) if mine < read);
            if let Some(p) = lq.last.filter(|_| !older) {
                last = Some(p);
            }
            if let Some(b) = lq.bid {
                bid = Some(b);
            }
            if let Some(a) = lq.ask {
                ask = Some(a);
            }
            if let Some(bs) = lq.bid_size {
                bid_size = Some(bs);
            }
            if let Some(asz) = lq.ask_size {
                ask_size = Some(asz);
            }
            if let Some(tms) = lq.trade_ms.filter(|_| !older) {
                trade_ms = Some(tms);
            }
            if let Some(f) = sfeed {
                used_feed = f;
            }
        }
        let close = num(&r["prevDailyBar"]["c"]);
        let open = num(&r["dailyBar"]["o"]);
        let high = num(&r["dailyBar"]["h"]);
        let low = num(&r["dailyBar"]["l"]);
        let volume = r["dailyBar"]["v"]
            .as_f64()
            .filter(|x| x.is_finite() && *x >= 0.0);
        let change_ratio = match (last, close) {
            (Some(l), Some(c)) if c > 0.0 => Some((l - c) / c),
            _ => None,
        };
        if last.is_none() && close.is_none() && bid.is_none() && ask.is_none() {
            continue;
        }
        out.push(json!({
            "symbol": sym,
            "last": last,
            "bid": bid,
            "ask": ask,
            "bid_size": bid_size,
            "ask_size": ask_size,
            "close": close,
            "open": open,
            "high": high,
            "low": low,
            "volume": volume,
            "change_ratio": change_ratio,
            "last_trade_ms": trade_ms,
            "quote_time_ms": quote_ms,
            "source": "alpaca",
            "feed": used_feed,
            "read_at": read_at,
            "src": format!("Alpaca {} snapshot, read at {read_at}", used_feed.to_ascii_uppercase()),
        }));
    }
    out
}

pub(crate) fn quote_seen(sym: &str, v: &Value) -> engine::sessions::QuoteSeen {
    let pos = |k: &str| v[k].as_f64().filter(|x| x.is_finite() && *x > 0.0);
    let at_ms = [v["last_trade_ms"].as_i64(), v["quote_time_ms"].as_i64()]
        .into_iter()
        .flatten()
        .max();
    let src = match (v["feed"] == "overnight", v["day_last"] == true) {
        (true, false) => format!("Alpaca's overnight quote for {sym}"),
        (true, true) => {
            format!("Alpaca's overnight quote for {sym} with the day feed's last price")
        }
        (false, true) => format!("Alpaca's day feed quote for {sym}"),
        (false, false) => format!("Alpaca's quote for {sym}"),
    };
    engine::sessions::QuoteSeen {
        last: pos("last"),
        bid: pos("bid"),
        ask: pos("ask"),
        at_ms,
        src,
    }
}

async fn off_task<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tokio::task::spawn_blocking(f)
        .await
        .unwrap_or_else(|_| Err("the Alpaca market-data step did not finish".into()))
}

fn parse_crypto_snapshots(
    raw: &Value,
    requested: &[(String, String)],
    read_at: &str,
) -> Vec<Value> {
    let map = raw
        .get("snapshots")
        .filter(|v| v.is_object())
        .unwrap_or(raw);
    let mut out = Vec::new();
    let pos = |v: &Value| v.as_f64().filter(|x| x.is_finite() && *x > 0.0);
    let nonneg = |v: &Value| v.as_f64().filter(|x| x.is_finite() && *x >= 0.0);
    for (orig_sym, pair) in requested {
        let Some(r) = map.get(pair) else {
            continue;
        };
        let bid = pos(&r["latestQuote"]["bp"]);
        let ask = pos(&r["latestQuote"]["ap"]);
        let bid_size = nonneg(&r["latestQuote"]["bs"]);
        let ask_size = nonneg(&r["latestQuote"]["as"]);
        let mid = bid.zip(ask).map(|(b, a)| (b + a) * 0.5);
        let last = pos(&r["latestTrade"]["p"])
            .or_else(|| pos(&r["minuteBar"]["c"]))
            .or(mid);
        let trade_ms = r["latestTrade"]["t"]
            .as_str()
            .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
            .map(|t| t.timestamp_millis());
        let quote_ms = r["latestQuote"]["t"]
            .as_str()
            .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
            .map(|t| t.timestamp_millis());
        let close = pos(&r["prevDailyBar"]["c"]);
        let open = pos(&r["dailyBar"]["o"]);
        let high = pos(&r["dailyBar"]["h"]);
        let low = pos(&r["dailyBar"]["l"]);
        let volume = nonneg(&r["dailyBar"]["v"]);
        let change_ratio = match (last, close) {
            (Some(l), Some(c)) if c > 0.0 => Some((l - c) / c),
            _ => None,
        };
        if last.is_none() && close.is_none() && bid.is_none() && ask.is_none() {
            continue;
        }
        out.push(json!({
            "symbol": orig_sym,
            "last": last,
            "bid": bid,
            "ask": ask,
            "bid_size": bid_size,
            "ask_size": ask_size,
            "close": close,
            "open": open,
            "high": high,
            "low": low,
            "volume": volume,
            "change_ratio": change_ratio,
            "last_trade_ms": trade_ms,
            "quote_time_ms": quote_ms,
            "source": "alpaca",
            "feed": "crypto",
            "read_at": read_at,
            "src": format!("Alpaca US crypto snapshot, read at {read_at}"),
        }));
    }
    out
}

fn fetch_crypto_bars_all(
    client: &Alpaca,
    pair: &str,
    tf: &str,
    start: chrono::DateTime<chrono::Utc>,
    end: chrono::DateTime<chrono::Utc>,
) -> Result<Vec<Value>, String> {
    let mut all = Vec::new();
    let mut page_tok: Option<String> = None;
    for _ in 0..MAX_BAR_PAGES {
        let (bytes, next) =
            client.crypto_bars(pair, tf, start, end, 10_000, "asc", page_tok.as_deref())?;
        let parsed: Value = serde_json::from_slice(&bytes)
            .map_err(|_| "Alpaca's crypto bars answer was not JSON".to_string())?;
        if let Some(arr) = parsed["bars"].as_array() {
            all.extend(arr.iter().cloned());
        }
        match next {
            Some(t) if !t.is_empty() => page_tok = Some(t),
            _ => break,
        }
    }
    Ok(all)
}

fn fetch_bars_all(
    client: &Alpaca,
    sym: &str,
    tf: &str,
    start: chrono::DateTime<chrono::Utc>,
    end: chrono::DateTime<chrono::Utc>,
    feed: &'static str,
) -> Result<Vec<Value>, String> {
    let mut all = Vec::new();
    let mut page_tok: Option<String> = None;
    for _ in 0..MAX_BAR_PAGES {
        let (bytes, next) = client.bars_with_feed(
            sym,
            tf,
            start,
            end,
            10_000,
            feed,
            "asc",
            page_tok.as_deref(),
        )?;
        let parsed: Value = serde_json::from_slice(&bytes)
            .map_err(|_| "Alpaca's bars answer was not JSON".to_string())?;
        if let Some(arr) = parsed["bars"].as_array() {
            all.extend(arr.iter().cloned());
        }
        match next {
            Some(t) if !t.is_empty() => page_tok = Some(t),
            _ => break,
        }
    }
    Ok(all)
}

fn fetch_trades_pages<F>(mut fetch_page: F) -> Result<Vec<(i64, f64, f64)>, String>
where
    F: FnMut(Option<&str>) -> Result<(Vec<u8>, Option<String>), String>,
{
    let mut all: Vec<(i64, f64, f64)> = Vec::new();
    let mut page_tok: Option<String> = None;
    for _ in 0..MAX_TRADE_PAGES {
        let (bytes, next) = fetch_page(page_tok.as_deref())?;
        let parsed: Value = serde_json::from_slice(&bytes)
            .map_err(|_| "Alpaca's trades answer was not JSON".to_string())?;
        if let Some(arr) = parsed["trades"].as_array() {
            for t in arr {
                let Some(ts) = t["t"]
                    .as_str()
                    .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
                    .map(|dt| dt.timestamp_millis())
                else {
                    continue;
                };
                let Some(px) = t["p"].as_f64().filter(|x| x.is_finite() && *x > 0.0) else {
                    continue;
                };
                let sz = t["s"]
                    .as_f64()
                    .filter(|x| x.is_finite() && *x >= 0.0)
                    .unwrap_or(0.0);
                all.push((ts, px, sz));
            }
        }
        if all.len() >= TRADES_RECENT_MAX {
            break;
        }
        match next {
            Some(t) if !t.is_empty() => page_tok = Some(t),
            _ => break,
        }
    }
    all.reverse();
    all.sort_by_key(|x| x.0);
    if all.len() > TRADES_RECENT_MAX {
        let excess = all.len() - TRADES_RECENT_MAX;
        all.drain(..excess);
    }
    Ok(all)
}

fn fetch_trades_recent(
    client: &Alpaca,
    sym: &str,
    start: chrono::DateTime<chrono::Utc>,
    end: chrono::DateTime<chrono::Utc>,
    feed: &'static str,
) -> Result<Vec<(i64, f64, f64)>, String> {
    fetch_trades_pages(|tok| {
        client.trades_with_feed(sym, start, end, TRADES_RECENT_MAX, feed, "desc", tok)
    })
}

impl<P: OrderPort + 'static, M: Messenger + Clone + 'static> Inner<P, M> {
    fn alpaca_market_client(&self) -> Result<Alpaca, String> {
        let env = station_core::Env::load(&self.root).map_err(|e| e.to_string())?;
        Alpaca::market_from_env(&env)
            .ok_or_else(|| "no Alpaca key is set on Setup; not asked".to_string())
    }

    pub(crate) async fn alpaca_bars_json(
        &self,
        sym: &str,
        size: &str,
        span: &str,
        ext: bool,
    ) -> Result<Value, ApiError> {
        let Some((tf, lookback_days, intra)) = bar_spec(size, span) else {
            return Err(ApiError::bad(format!(
                "{size} over {span}: not a pair the chart asks Alpaca"
            )));
        };
        if let Some(pair) = crate::crypto_pair_of(sym) {
            let ext = intra;
            let key = format!("bars:crypto:{pair}:{size}:{span}");
            if let Some(mut v) = self
                .alpaca_market
                .kept
                .get(&key, if intra { INTRADAY_KEEP } else { DAY_KEEP })
            {
                self.attach_volume_stats(sym, &mut v);
                return Ok(v);
            }
            let now = self.host.now();
            let read_at = Utc::now().to_rfc3339();
            let mut v = json!({
                "symbol": sym,
                "size": size,
                "span": span,
                "intraday": intra,
                "source": "alpaca",
                "ext": ext,
                "read_at_utc": now.to_rfc3339(),
            });
            let start = if intra && span == "1 D" {
                now - chrono::Duration::hours(24)
            } else if intra && span == "5 D" {
                now - chrono::Duration::days(5)
            } else {
                now - chrono::Duration::days(lookback_days)
            };
            let client = match self.alpaca_market_client() {
                Ok(c) => c,
                Err(e) => {
                    v["bars"] = json!([]);
                    v["feed"] = json!("crypto");
                    v["problem"] = json!(e);
                    return Ok(v);
                }
            };
            let p1 = pair.clone();
            let res = off_task(move || fetch_crypto_bars_all(&client, &p1, tf, start, now)).await;
            match res {
                Ok(raw_bars) => {
                    let bars = format_bars(&raw_bars, intra, true, false);
                    v["bars"] = json!(bars);
                    v["feed"] = json!("crypto");
                    v["src"] = json!(format!(
                        "Alpaca US crypto bars ({tf}, 24/7), read at {read_at}; shown only, never kept; times are New York's"
                    ));
                    self.alpaca_market.keep(key, v.clone());
                    self.attach_volume_stats(sym, &mut v);
                }
                Err(e) => {
                    v["bars"] = json!([]);
                    v["feed"] = json!("crypto");
                    v["problem"] = json!(e);
                }
            }
            return Ok(v);
        }
        let ext = ext && intra;
        let key = format!("bars:{sym}:{size}:{span}:{ext}");
        if let Some(mut v) = self
            .alpaca_market
            .kept
            .get(&key, if intra { INTRADAY_KEEP } else { DAY_KEEP })
        {
            self.attach_volume_stats(sym, &mut v);
            return Ok(v);
        }
        let now = self.host.now();
        let read_at = Utc::now().to_rfc3339();
        let mut v = json!({
            "symbol": sym,
            "size": size,
            "span": span,
            "intraday": intra,
            "source": "alpaca",
            "ext": ext,
            "read_at_utc": now.to_rfc3339(),
        });

        let mut used_feed = if self.alpaca_market.try_sip() {
            "sip"
        } else {
            "iex"
        };
        let start = now - chrono::Duration::days(lookback_days);
        let client = match self.alpaca_market_client() {
            Ok(c) => c,
            Err(e) => {
                v["bars"] = json!([]);
                v["problem"] = json!(e);
                return Ok(v);
            }
        };

        let s1 = sym.to_string();
        let first = off_task({
            let env = station_core::Env::load(&self.root).ok();
            let c1 = env.as_ref().and_then(Alpaca::market_from_env);
            move || {
                let c = c1.ok_or_else(|| "no Alpaca key is set on Setup".to_string())?;
                fetch_bars_all(&c, &s1, tf, start, now, used_feed)
            }
        })
        .await;

        let res = match first {
            Err(ref e) if used_feed == "sip" && vendors::alpaca_sip_denied(e) => {
                self.alpaca_market.note_sip_denied();
                used_feed = "iex";
                let s2 = sym.to_string();
                off_task(move || fetch_bars_all(&client, &s2, tf, start, now, "iex")).await
            }
            other => other,
        };

        match res {
            Ok(raw_bars) => {
                let bars = format_bars(&raw_bars, intra, ext, span == "1 D");
                v["bars"] = json!(bars);
                v["feed"] = json!(used_feed);
                v["src"] = json!(format!(
                    "Alpaca {} bars ({tf}, {}), read at {read_at}; shown only, never kept; times are New York's",
                    used_feed.to_ascii_uppercase(),
                    if !intra {
                        "split-adjusted daily"
                    } else if ext {
                        "pre-market, regular, after hours and overnight"
                    } else {
                        "regular hours"
                    }
                ));
                crate::scanner::view::add_session_marks(&mut v);
                if !intra && !crate::schwab_market::one_exchange(&v) {
                    self.record_day_vols(sym, crate::schwab_market::parse_daily_vols(&v));
                }
                self.alpaca_market.keep(key, v.clone());
                self.attach_volume_stats(sym, &mut v);
            }
            Err(e) => {
                v["bars"] = json!([]);
                v["feed"] = json!(used_feed);
                v["problem"] = json!(e);
            }
        }
        Ok(v)
    }

    /// Alpaca's snapshots as they came, by symbol: each quote and trade with its own time.
    pub(crate) async fn alpaca_snapshots(
        &self,
        symbols: &[String],
        feed: &'static str,
    ) -> Result<Value, String> {
        let client = self.alpaca_market_client()?;
        let custom = self.alpaca_market.custom_snapshots();
        let syms = symbols.to_vec();
        let bytes = off_task(move || match custom {
            Some(f) => f(&syms, feed),
            None => client.snapshots_with_feed(&syms, feed),
        })
        .await?;
        serde_json::from_slice(&bytes)
            .map_err(|_| "Alpaca's snapshot answer was not JSON".to_string())
    }

    pub(crate) async fn alpaca_quotes_json(
        &self,
        symbols: &[String],
    ) -> Result<(Vec<Value>, &'static str), String> {
        self.alpaca_quotes_kept(symbols, QUOTE_KEEP, true).await
    }

    async fn alpaca_quotes_kept(
        &self,
        symbols: &[String],
        keep: Duration,
        live: bool,
    ) -> Result<(Vec<Value>, &'static str), String> {
        let mut stocks: Vec<String> = Vec::new();
        let mut crypto_req: Vec<(String, String)> = Vec::new();
        let mut crypto_pairs: Vec<String> = Vec::new();
        for s in symbols {
            if let Some(pair) = crate::crypto_pair_of(s) {
                if !crypto_pairs.contains(&pair) {
                    crypto_pairs.push(pair.clone());
                }
                crypto_req.push((s.clone(), pair));
            } else {
                stocks.push(s.clone());
            }
        }
        let mut by_sym: HashMap<String, Value> = HashMap::new();
        let mut used_feed = if stocks.is_empty() && !crypto_req.is_empty() {
            "crypto"
        } else if self.alpaca_market.try_sip() {
            "sip"
        } else {
            "iex"
        };

        if !stocks.is_empty() {
            if live {
                self.alpaca_market.want_stream(&stocks, &self.root);
            }
            let key = format!("quotes:{used_feed}:{}", stocks.join(","));
            let read_at = self.alpaca_market.kept.read_at(&key, keep);
            let stock_rows = if let Some(raw) = self.alpaca_market.kept.get(&key, keep) {
                parse_snapshots(
                    &raw,
                    &stocks,
                    used_feed,
                    &read_at,
                    Some(&self.alpaca_market.stream),
                )
            } else {
                let raw = match self.alpaca_snapshots(&stocks, used_feed).await {
                    Err(ref e) if used_feed == "sip" && vendors::alpaca_sip_denied(e) => {
                        self.alpaca_market.note_sip_denied();
                        used_feed = "iex";
                        self.alpaca_snapshots(&stocks, used_feed).await?
                    }
                    other => other?,
                };
                let keep_key = format!("quotes:{used_feed}:{}", stocks.join(","));
                self.alpaca_market.keep(keep_key, raw.clone());
                self.alpaca_market
                    .lines()
                    .closes(&raw, used_feed, self.host.now());
                parse_snapshots(
                    &raw,
                    &stocks,
                    used_feed,
                    &read_at,
                    Some(&self.alpaca_market.stream),
                )
            };
            for v in stock_rows {
                if let Some(sym) = v.get("symbol").and_then(Value::as_str) {
                    by_sym.insert(sym.to_string(), v);
                }
            }
        }

        if !crypto_req.is_empty() {
            let key = format!("crypto_quotes:{}", crypto_pairs.join(","));
            let read_at = self.alpaca_market.kept.read_at(&key, QUOTE_KEEP);
            let raw = if let Some(raw) = self.alpaca_market.kept.get(&key, QUOTE_KEEP) {
                raw
            } else {
                let client = self.alpaca_market_client()?;
                let p1 = crypto_pairs.clone();
                let bytes = off_task(move || client.crypto_snapshots(&p1)).await?;
                let parsed: Value = serde_json::from_slice(&bytes)
                    .map_err(|_| "Alpaca's crypto snapshot answer was not JSON".to_string())?;
                self.alpaca_market.keep(key, parsed.clone());
                parsed
            };
            for v in parse_crypto_snapshots(&raw, &crypto_req, &read_at) {
                if let Some(sym) = v.get("symbol").and_then(Value::as_str) {
                    by_sym.insert(sym.to_string(), v);
                }
            }
        }

        let out = symbols
            .iter()
            .filter_map(|s| by_sym.get(s).cloned())
            .collect();
        Ok((out, used_feed))
    }

    pub(crate) async fn alpaca_session_quote(
        &self,
        sym: &str,
    ) -> Option<engine::sessions::QuoteSeen> {
        if self.alpaca_market_client().is_err() {
            return None;
        }
        let v = self
            .alpaca_quotes_json(&[sym.to_string()])
            .await
            .ok()?
            .0
            .into_iter()
            .next()?;
        Some(quote_seen(sym, &v))
    }

    /// One stock's row in the overnight session, from Alpaca's overnight feed, which can run
    /// late: until a trade of this night shows, the last price is the day feed's (`day_last`).
    /// With no answer from it, the day feed's row.
    pub(crate) async fn alpaca_night_row(&self, sym: &str, now: DateTime<Utc>) -> Option<Value> {
        const FEED: &str = "overnight";
        let one = [sym.to_string()];
        let key = format!("quotes:{FEED}:{sym}");
        let read_at = self.alpaca_market.kept.read_at(&key, QUOTE_KEEP);
        let raw = match self.alpaca_market.kept.get(&key, QUOTE_KEEP) {
            Some(raw) => Some(raw),
            None => {
                let asked = self.alpaca_snapshots(&one, FEED);
                let raw = tokio::time::timeout(NIGHT_WITHIN, asked).await;
                let raw = raw.ok().and_then(Result::ok);
                if let Some(r) = &raw {
                    self.alpaca_market.keep(key, r.clone());
                }
                raw
            }
        };
        let night = raw.and_then(|r| {
            parse_snapshots(&r, &one, FEED, &read_at, None)
                .into_iter()
                .next()
        });
        let since = calendar::limit_day_start(now).map(|t| t.timestamp_millis());
        let tonight = |v: &Value| {
            let at = v["last_trade_ms"].as_i64();
            at.zip(since).is_some_and(|(t, s)| t >= s)
        };
        if night.as_ref().is_some_and(tonight) {
            return night;
        }
        let day = tokio::time::timeout(DAY_WITHIN, self.alpaca_quotes_json(&one)).await;
        let day = day.ok().and_then(Result::ok);
        let mut day = day.and_then(|(rows, _)| rows.into_iter().next());
        if let Some(d) = &mut day {
            d["day_last"] = json!(true);
        }
        let Some(mut night) = night else {
            return day;
        };
        let day = day.unwrap_or_default();
        for k in ["last", "last_trade_ms", "day_last"] {
            night[k] = day[k].clone();
        }
        Some(night)
    }

    pub(crate) async fn alpaca_trades_json(&self, sym: &str, mins: i64) -> Value {
        let key = format!("trades:{sym}:{mins}");
        if let Some(v) = self.alpaca_market.kept.get(&key, TRADES_KEEP) {
            return v;
        }
        let now = self.host.now();
        let start = now - chrono::Duration::minutes(mins);
        let mut used_feed = if self.alpaca_market.try_sip() {
            "sip"
        } else {
            "iex"
        };
        let custom = self.alpaca_market.custom_trades_page();
        let client = if custom.is_none() {
            match self.alpaca_market_client() {
                Ok(c) => Some(c),
                Err(e) => {
                    return json!({
                        "symbol": sym,
                        "feed": used_feed,
                        "ticks": [],
                        "problem": e,
                    });
                }
            }
        } else {
            None
        };
        let s1 = sym.to_string();
        let env = if custom.is_none() {
            station_core::Env::load(&self.root).ok()
        } else {
            None
        };
        let c1 = env.as_ref().and_then(Alpaca::market_from_env);
        let custom1 = custom.clone();
        let first = off_task(move || match custom1 {
            Some(f) => fetch_trades_pages(|tok| f(&s1, start, now, used_feed, tok)),
            None => {
                let c = c1.ok_or_else(|| "no Alpaca key is set on Setup".to_string())?;
                fetch_trades_recent(&c, &s1, start, now, used_feed)
            }
        })
        .await;
        let res = match first {
            Err(ref e) if used_feed == "sip" && vendors::alpaca_sip_denied(e) => {
                self.alpaca_market.note_sip_denied();
                used_feed = "iex";
                let s2 = sym.to_string();
                let custom2 = custom.clone();
                off_task(move || match custom2 {
                    Some(f) => fetch_trades_pages(|tok| f(&s2, start, now, "iex", tok)),
                    None => {
                        let c =
                            client.ok_or_else(|| "no Alpaca key is set on Setup".to_string())?;
                        fetch_trades_recent(&c, &s2, start, now, "iex")
                    }
                })
                .await
            }
            other => other,
        };
        match res {
            Ok(rows) => {
                let ticks: Vec<Value> = rows
                    .into_iter()
                    .map(|(ms, px, sz)| json!({"time_ms": ms, "price": px, "volume": sz}))
                    .collect();
                let v = json!({
                    "symbol": sym,
                    "feed": used_feed,
                    "ticks": ticks,
                });
                self.alpaca_market.keep(key, v.clone());
                v
            }
            Err(e) => json!({
                "symbol": sym,
                "feed": used_feed,
                "ticks": [],
                "problem": e,
            }),
        }
    }
}

pub async fn status<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
) -> Answer {
    app.require(&headers)?;
    let usable = station_core::Env::load(&app.root)
        .ok()
        .and_then(|e| Alpaca::market_from_env(&e))
        .is_some();
    let feed = app.alpaca_market.active_feed();
    let stream_connected = app.alpaca_market.stream_connected();
    Ok(Json(json!({
        "usable": usable,
        "feed": feed,
        "stream_connected": stream_connected,
        "offers": offers(),
        "words": if usable {
            ""
        } else {
            "No Alpaca API key is saved on Setup"
        },
        "src": format!("Alpaca stock market data ({feed})"),
    })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QuoteQuery {
    symbols: String,
    /// One stock's quote for the overnight session.
    #[serde(default)]
    overnight: bool,
    /// Prices to look at in passing: the live stream, which keeps so many stocks, is not asked.
    #[serde(default)]
    glance: bool,
}

pub async fn quotes<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Query(q): Query<QuoteQuery>,
) -> Answer {
    app.require(&headers)?;
    let symbols: Vec<String> = q
        .symbols
        .split(',')
        .map(|s| s.trim().to_ascii_uppercase())
        .filter(|s| !s.is_empty())
        .collect();
    if symbols.is_empty()
        || symbols.len() > QUOTE_SYMBOLS_MAX
        || !symbols
            .iter()
            .all(|s| vendors::alpaca_symbol_ok(s) || crate::crypto_pair_of(s).is_some())
    {
        return Err(ApiError::bad(format!("1 to {QUOTE_SYMBOLS_MAX} symbols")));
    }
    let stream_connected = app.alpaca_market.stream_connected();
    if q.overnight {
        let [sym] = &symbols[..] else {
            return Err(ApiError::bad("one symbol for the overnight session"));
        };
        if !vendors::alpaca_symbol_ok(sym) {
            return Err(ApiError::bad("a stock for the overnight session"));
        }
        // A look at night is two requests: the overnight feed's, and the day feed's behind it.
        let market = &app.alpaca_market;
        market.screen_keep(&format!("night day:{sym}"));
        let key = format!("night:{sym}");
        let keep = market.screen_keep(&key);
        // Kept apart from the feeds' own answers, so an order's check never takes a screen's.
        let rows = match market.kept.get(&key, keep) {
            Some(rows) => rows,
            None => {
                let row = app.alpaca_night_row(sym, app.host.now()).await;
                let rows = json!(Vec::from_iter(row));
                market.keep(key, rows.clone());
                rows
            }
        };
        return Ok(Json(json!({
            "quotes": rows,
            "feed": "overnight",
            "stream_connected": stream_connected,
        })));
    }
    let keep = app.alpaca_market.screen_keep(&symbols.join(","));
    Ok(Json(
        match app.alpaca_quotes_kept(&symbols, keep, !q.glance).await {
            Ok((list, feed)) => json!({
                "quotes": list,
                "feed": feed,
                "stream_connected": stream_connected,
            }),
            Err(e) => json!({
                "quotes": [],
                "feed": app.alpaca_market.active_feed(),
                "stream_connected": stream_connected,
                "problem": e,
            }),
        },
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TradesQuery {
    symbol: String,
    #[serde(default)]
    mins: Option<i64>,
}

/// Recent stock trade ticks from Alpaca for second-level historical chart backfill.
pub async fn trades<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Query(q): Query<TradesQuery>,
) -> Answer {
    app.require(&headers)?;
    let sym = q.symbol.trim().to_ascii_uppercase();
    if !vendors::alpaca_symbol_ok(&sym) {
        return Err(ApiError::bad("invalid symbol"));
    }
    let mins = q.mins.unwrap_or(60).clamp(1, 360);
    Ok(Json(app.alpaca_trades_json(&sym, mins).await))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StreamQuery {
    symbol: String,
}

pub async fn stream<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Query(q): Query<StreamQuery>,
) -> Result<axum::response::Response, ApiError> {
    use crate::newsfeed::{sse_answer, sse_send};
    use tokio::sync::broadcast::error::RecvError;

    app.require(&headers)?;
    let sym = q.symbol.trim().to_ascii_uppercase();
    if !vendors::alpaca_symbol_ok(&sym) {
        return Err(ApiError::bad("invalid symbol"));
    }

    let mut rx = app.alpaca_market.stream.subscribe();
    app.alpaca_market.want_chart(&sym, &app.root);

    let initial_quote = app.alpaca_market.stream.live_for(&sym).map(|(lq, sfeed)| {
        json!({
            "symbol": sym,
            "last": lq.last,
            "bid": lq.bid,
            "ask": lq.ask,
            "trade_ms": lq.trade_ms,
            "feed": sfeed.unwrap_or_else(|| app.alpaca_market.active_feed()),
        })
    });
    let recent = app.alpaca_market.stream.recent_trades_for(&sym);
    let active_feed = app.alpaca_market.active_feed();
    let stream_connected = app.alpaca_market.stream_connected();

    let (tx, out_rx) = tokio::sync::mpsc::channel(64);
    let req_headers = headers.clone();
    tokio::spawn(async move {
        let ready = json!({
            "ok": true,
            "symbol": sym,
            "feed": active_feed,
            "stream_connected": stream_connected,
            "quote": initial_quote,
            "recent_trades": recent,
        });
        if !sse_send(&tx, "ready", ready.to_string()).await {
            return;
        }
        let mut session_tick = tokio::time::interval(Duration::from_secs(15));
        session_tick.tick().await;
        let mut look = tokio::time::interval(Duration::from_secs(1));
        let mut watch = LineWatch::default();
        loop {
            tokio::select! {
                _ = tx.closed() => break,
                _ = look.tick() => {
                    let (connected, carried) = app.alpaca_market.stream.carries(&sym);
                    if watch.over(Instant::now(), connected, carried) {
                        break;
                    }
                }
                _ = session_tick.tick() => {
                    if !app.logged_in(&req_headers) {
                        break;
                    }
                    app.alpaca_market.want_chart(&sym, &app.root);
                }
                got = rx.recv() => {
                    match got {
                        Ok(tick) if tick.symbol == sym => {
                            let payload = json!({
                                "symbol": tick.symbol,
                                "last": tick.last,
                                "size": tick.size,
                                "bid": tick.bid,
                                "ask": tick.ask,
                                "trade_ms": tick.trade_ms,
                                "feed": tick.feed,
                            });
                            if !sse_send(&tx, "tick", payload.to_string()).await {
                                break;
                            }
                        }
                        Ok(_) => {}
                        Err(RecvError::Lagged(_)) => {}
                        Err(RecvError::Closed) => break,
                    }
                }
            }
        }
    });

    Ok(sse_answer(out_rx))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{TcpListener, TcpStream};

    #[test]
    fn sip_denial_caches_and_resets() {
        let m = MState::default();
        assert!(m.try_sip());
        assert_eq!(m.active_feed(), "sip");
        m.note_sip_denied();
        assert!(!m.try_sip());
        assert_eq!(m.active_feed(), "iex");
        m.clear_sip_denied();
        assert!(m.try_sip());
        assert_eq!(m.active_feed(), "sip");
    }

    #[test]
    fn the_small_feed_gives_way_once_the_full_one_may_answer_again() {
        let ago = |d| Instant::now().checked_sub(d);
        let mut since = None;
        let refused = Mutex::new(Some(Instant::now()));
        assert!(!MState::full_is_due(&refused, &mut since) && since.is_none());
        // The hour is over: not at once, and not where another request is refused meanwhile.
        for open in [None, ago(SIP_RETRY_AFTER)] {
            *refused.lock().unwrap() = open;
            since = None;
            assert!(!MState::full_is_due(&refused, &mut since));
            since = ago(SIP_SETTLES);
            assert!(MState::full_is_due(&refused, &mut since));
        }
        *refused.lock().unwrap() = Some(Instant::now());
        assert!(!MState::full_is_due(&refused, &mut since) && since.is_none());
    }

    #[test]
    fn format_bars_filters_rth_and_keeps_latest_day_for_1d() {
        let raw = vec![
            json!({"t": "2026-12-16T14:30:00Z", "o": 10.0, "h": 11.0, "l": 9.5, "c": 10.5, "v": 100}),
            json!({"t": "2026-12-17T10:00:00Z", "o": 11.0, "h": 12.0, "l": 10.8, "c": 11.5, "v": 50}),
            json!({"t": "2026-12-17T14:30:00Z", "o": 11.5, "h": 12.5, "l": 11.4, "c": 12.2, "v": 200}),
            json!({"t": "2026-12-17T22:00:00Z", "o": 12.2, "h": 12.8, "l": 12.1, "c": 12.6, "v": 80}),
        ];
        let ext_1d = format_bars(&raw, true, true, true);
        assert_eq!(ext_1d.len(), 3, "{ext_1d:?}");
        let rth_1d = format_bars(&raw, true, false, true);
        assert_eq!(rth_1d.len(), 1, "{rth_1d:?}");
        assert_eq!(rth_1d[0]["close"], 12.2);
        let daily = format_bars(&raw[..3], false, false, false);
        assert_eq!(daily.len(), 2);
        assert_eq!(daily[0]["time"], "2026-12-16");
        assert_eq!(daily[1]["time"], "2026-12-17");
    }

    #[test]
    fn stock_stream_handles_sip_405_fallback_and_live_quotes() {
        let stream = Arc::new(AlpacaStockStream::default());
        stream.want(&["NVDA".into()]);

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = std::thread::spawn(move || {
            let (conn, _) = listener.accept().unwrap();
            let mut ws = tungstenite::accept(conn).unwrap();
            ws.send(Message::Text(
                json!([{"T": "success", "msg": "connected"}]).to_string(),
            ))
            .unwrap();
            let _auth = ws.read().unwrap();
            ws.send(Message::Text(
                json!([{"T": "success", "msg": "authenticated"}]).to_string(),
            ))
            .unwrap();
            let sub = ws.read().unwrap();
            let sub_v: Value = serde_json::from_str(sub.to_text().unwrap()).unwrap();
            assert_eq!(sub_v["action"], "subscribe");
            assert_eq!(sub_v["trades"], json!(["NVDA"]));
            ws.send(Message::Text(
                json!([{"T": "error", "code": 405, "msg": "subscription does not permit querying SIP"}])
                    .to_string(),
            ))
            .unwrap();
            let _ = ws.close(None);
        });

        let end = stream.run_session(
            &format!("ws://{addr}/v2/sip"),
            "KEY",
            "SEC",
            "sip",
            Duration::from_secs(2),
            || false,
        );
        handle.join().unwrap();
        assert_eq!(end, StreamEnd::DowngradeIex);
        assert!(!stream.connected());

        // Apply live trade & quote frames directly and inspect parsed snapshot override.
        let mut rx = stream.subscribe();
        assert!(matches!(
            stream.apply_frame(
                &json!([
                    {"T": "q", "S": "NVDA", "bp": 140.1, "bs": 2, "ap": 140.2, "as": 3},
                    {"T": "t", "S": "NVDA", "p": 140.15, "s": 50, "t": "2026-12-17T15:00:00Z"}
                ])
                .to_string(),
                STREAM_QUOTES_MAX,
                "iex"
            ),
            FrameOutcome::Ok
        ));
        let ev1 = rx.try_recv().expect("quote broadcast");
        assert_eq!(ev1.symbol, "NVDA");
        assert_eq!(ev1.bid, Some(140.1));
        assert_eq!(ev1.ask, Some(140.2));
        let ev2 = rx.try_recv().expect("trade broadcast");
        assert_eq!(ev2.symbol, "NVDA");
        assert_eq!(ev2.last, Some(140.15));
        assert_eq!(ev2.size, Some(50.0));
        let recent = stream.recent_trades_for("NVDA");
        assert_eq!(recent.len(), 1);
        assert_eq!(recent[0].1, 140.15);
        assert_eq!(recent[0].2, 50.0);

        let parsed = parse_snapshots(
            &json!({"NVDA": {"prevDailyBar": {"c": 138.0}}}),
            &["NVDA".into()],
            "iex",
            "2026-12-17T15:00:01Z",
            Some(&stream),
        );
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0]["last"], 140.15);
        assert_eq!(parsed[0]["bid"], 140.1);
        assert_eq!(parsed[0]["ask"], 140.2);

        // Verify recent_trades ring buffer is capped at STREAM_RECENT_TRADES_MAX.
        for k in 0..(STREAM_RECENT_TRADES_MAX + 15) {
            let px = 140.0 + (k as f64) * 0.01;
            stream.apply_frame(
                &json!([{"T": "t", "S": "NVDA", "p": px, "s": 1, "t": "2026-12-17T15:00:02Z"}])
                    .to_string(),
                STREAM_QUOTES_MAX,
                "iex",
            );
        }
        assert_eq!(
            stream.recent_trades_for("NVDA").len(),
            STREAM_RECENT_TRADES_MAX
        );
    }

    /// Serves one connection: says it is open, takes the login, and then hands over to `f`.
    fn made_up_stream(
        f: impl FnOnce(&mut tungstenite::WebSocket<TcpStream>) + Send + 'static,
    ) -> (String, std::thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("ws://{}/v2/x", listener.local_addr().unwrap());
        let handle = std::thread::spawn(move || {
            let (conn, _) = listener.accept().unwrap();
            let mut ws = tungstenite::accept(conn).unwrap();
            say(&mut ws, json!([{"T": "success", "msg": "connected"}]));
            ws.read().unwrap();
            say(&mut ws, json!([{"T": "success", "msg": "authenticated"}]));
            f(&mut ws);
        });
        (url, handle)
    }
    fn say(ws: &mut tungstenite::WebSocket<TcpStream>, v: Value) {
        ws.send(Message::Text(v.to_string())).unwrap();
    }
    fn next_ask(ws: &mut tungstenite::WebSocket<TcpStream>) -> Value {
        loop {
            if let Message::Text(t) = ws.read().unwrap() {
                return serde_json::from_str(&t).unwrap();
            }
        }
    }

    #[test]
    fn the_full_feed_is_asked_for_the_bands_after_the_prices() {
        let stream = AlpacaStockStream::default();
        stream.want(&["NVDA".into()]);
        stream.want_bands(&["ABCD".into()]);
        let (url, server) = made_up_stream(|ws| {
            assert_eq!(next_ask(ws)["trades"], json!(["NVDA"]));
            say(ws, json!([{"T": "subscription", "trades": ["NVDA"]}]));
            assert_eq!(
                next_ask(ws),
                json!({"action": "subscribe", "lulds": ["ABCD", "NVDA"]})
            );
            say(
                ws,
                json!([{"T": "subscription", "lulds": ["ABCD", "NVDA"]}]),
            );
            ws.close(None).unwrap();
        });
        let end = stream.run_session(&url, "KEY", "SEC", "sip", Duration::from_secs(5), || false);
        server.join().unwrap();
        assert_eq!(end, StreamEnd::Closed);
        assert!(stream.lock().carried.is_empty());
    }

    #[test]
    fn a_plan_without_the_bands_keeps_its_prices() {
        let stream = AlpacaStockStream::default();
        stream.want(&["NVDA".into()]);
        let (url, server) = made_up_stream(|ws| {
            next_ask(ws);
            say(ws, json!([{"T": "subscription", "trades": ["NVDA"]}]));
            assert_eq!(next_ask(ws)["lulds"], json!(["NVDA"]));
            say(
                ws,
                json!([{"T": "error", "code": 409, "msg": "insufficient subscription"}]),
            );
            say(ws, json!([{"T": "t", "S": "NVDA", "p": 140.5, "s": 100}]));
            ws.close(None).unwrap();
        });
        let end = stream.run_session(&url, "KEY", "SEC", "sip", Duration::from_secs(5), || false);
        server.join().unwrap();
        assert_eq!(end, StreamEnd::Closed, "not sent to the smaller feed");
        assert_eq!(stream.recent_trades_for("NVDA").len(), 1);
    }

    #[test]
    fn the_small_feed_is_not_held_open_for_bands() {
        let stream = AlpacaStockStream::default();
        stream.want_bands(&["ABCD".into()]);
        let (url, server) = made_up_stream(|ws| {
            let asked = matches!(ws.read(), Ok(Message::Text(_)));
            assert!(!asked, "nothing was asked for");
        });
        let end = stream.run_session(
            &url,
            "KEY",
            "SEC",
            "iex",
            Duration::from_millis(300),
            || false,
        );
        server.join().unwrap();
        assert_eq!(end, StreamEnd::Idle);
    }

    fn trade(sym: &str, price: f64, at: &str) -> Value {
        json!({"T": "t", "S": sym, "p": price, "s": 100, "t": at})
    }

    /// A stock's quote as the screens get it, with Alpaca's own answer holding this last trade.
    fn shown(stream: &AlpacaStockStream, price: f64, at: &str) -> Value {
        let raw =
            json!({"NVDA": {"latestTrade": {"p": price, "t": at}, "prevDailyBar": {"c": 100.0}}});
        parse_snapshots(&raw, &["NVDA".into()], "iex", at, Some(stream)).remove(0)
    }

    #[test]
    fn a_trade_from_before_a_break_is_not_laid_over_a_newer_answer() {
        let stream = AlpacaStockStream::default();
        let hear = |v: Value| {
            stream.apply_frame(&v.to_string(), STREAM_QUOTES_MAX, "iex");
        };
        stream.set_connected(true, Some("iex"));
        hear(json!([trade("NVDA", 140.0, "2026-12-17T15:00:00Z")]));
        stream.set_connected(false, None);
        stream.set_connected(true, Some("iex"));
        hear(json!([{"T": "q", "S": "NVDA", "bp": 150.0, "ap": 150.2}]));
        let q = shown(&stream, 150.1, "2026-12-17T15:20:00Z");
        assert_eq!(q["last"], 150.1, "{q}");
        assert_eq!(q["bid"], 150.0, "{q}");
        assert_eq!(q["last_trade_ms"], 1_797_520_800_000i64, "{q}");
        assert!((q["change_ratio"].as_f64().unwrap() - 0.501).abs() < 1e-9);
    }

    #[test]
    fn the_newer_of_the_two_trades_is_shown() {
        let stream = AlpacaStockStream::default();
        let t = json!([trade("NVDA", 140.0, "2026-12-17T15:00:00Z")]);
        stream.apply_frame(&t.to_string(), STREAM_QUOTES_MAX, "iex");
        assert_eq!(shown(&stream, 150.1, "2026-12-17T15:00:01Z")["last"], 150.1);
        assert_eq!(shown(&stream, 150.1, "2026-12-17T14:59:59Z")["last"], 140.0);
    }

    #[test]
    fn a_stock_let_go_leaves_no_price_behind() {
        let stream = Arc::new(AlpacaStockStream::default());
        stream.want(&["ABCD".into(), "NVDA".into()]);
        let s = Arc::clone(&stream);
        let (url, server) = made_up_stream(move |ws| {
            next_ask(ws);
            say(ws, json!([trade("NVDA", 140.0, "2026-12-17T15:00:00Z")]));
            while s.live_for("NVDA").is_none() {
                std::thread::sleep(Duration::from_millis(10));
            }
            s.lock().want.remove("NVDA");
            assert_eq!(next_ask(ws)["action"], "unsubscribe");
            say(ws, json!([trade("ABCD", 5.0, "2026-12-17T15:00:01Z")]));
            while s.live_for("ABCD").is_none() {
                std::thread::sleep(Duration::from_millis(10));
            }
            let left: Vec<String> = s.lock().quotes.keys().cloned().collect();
            ws.close(None).unwrap();
            assert_eq!(left, ["ABCD"]);
        });
        stream.run_session(&url, "KEY", "SEC", "iex", Duration::from_secs(5), || false);
        server.join().unwrap();
    }

    #[test]
    fn the_small_feed_carries_the_charts_and_the_held_before_the_others() {
        let stream = AlpacaStockStream::default();
        let others: Vec<String> = (10..50).map(|n| format!("A{n}")).collect();
        stream.want(&others);
        stream.want(&["WXYZ".into(), "ZZZ".into()]);
        stream.put_first("WXYZ");
        stream.set_held(["ZZZ".into(), "HELD".into()].into());
        let (url, server) = made_up_stream(|ws| {
            let asked = next_ask(ws)["trades"].as_array().unwrap().clone();
            ws.close(None).unwrap();
            assert_eq!(asked.len(), IEX_STREAM_LIMIT);
            assert!(asked.contains(&json!("WXYZ")) && asked.contains(&json!("ZZZ")));
            assert!(!asked.contains(&json!("HELD")), "held, not asked for");
            assert!(asked.contains(&json!("A10")) && !asked.contains(&json!("A49")));
        });
        stream.run_session(&url, "KEY", "SEC", "iex", Duration::from_secs(5), || false);
        server.join().unwrap();
    }

    #[test]
    fn a_connection_that_went_dead_is_ended_and_a_quiet_one_is_kept() {
        let ends_after = |answers: bool| {
            let stream = AlpacaStockStream {
                quiet: Duration::from_millis(600),
                ..Default::default()
            };
            stream.want(&["NVDA".into()]);
            let (url, server) = made_up_stream(move |ws| {
                next_ask(ws);
                let from = Instant::now();
                while from.elapsed() < Duration::from_secs(2) {
                    // A read answers the pings.
                    if answers {
                        ws.read().unwrap();
                    } else {
                        std::thread::sleep(Duration::from_millis(50));
                    }
                }
            });
            let from = Instant::now();
            stream.run_session(&url, "KEY", "SEC", "iex", Duration::from_secs(9), || false);
            let took = from.elapsed();
            assert!(!stream.connected());
            server.join().unwrap();
            took
        };
        assert!(ends_after(false) < Duration::from_millis(1700));
        assert!(ends_after(true) >= Duration::from_secs(2));
    }

    #[test]
    fn a_chart_s_line_waits_out_a_reconnect_and_ends_when_its_prices_do_not_come_back() {
        let from = Instant::now();
        let at = |s: u64| from + Duration::from_secs(s);
        // Seconds without prices, by whether the connection is open.
        let ends = |connected: bool| {
            let mut w = LineWatch::default();
            assert!(!w.over(at(0), true, true));
            (1..60).find(|s| w.over(at(*s), connected, false))
        };
        assert_eq!(ends(false), Some(21));
        assert_eq!(ends(true), Some(9));
        let mut w = LineWatch::default();
        for s in 0..18 {
            assert!(!w.over(at(s), false, false));
        }
        assert!(
            !w.over(at(18), true, false),
            "open again, not yet asked for"
        );
        assert!(!w.over(at(19), true, true));
        assert!(!w.over(at(25), false, false), "counted from anew");
    }

    #[test]
    fn many_screens_asking_do_not_use_up_the_small_feeds_requests() {
        let m = MState::default();
        for n in 0..5 {
            assert_eq!(m.screen_keep(&n.to_string()), QUOTE_KEEP, "the full feed");
        }
        let m = MState::default();
        m.note_sip_denied();
        assert_eq!(m.screen_keep("AAA"), QUOTE_KEEP);
        assert_eq!(m.screen_keep("AAA"), QUOTE_KEEP);
        for n in 1..=9 {
            m.screen_keep(&n.to_string());
        }
        let keep = m.screen_keep("AAA");
        assert!(keep.as_secs_f64() * 100.0 >= 10.0 * 60.0, "{keep:?}");
    }

    #[test]
    fn recent_trades_parse_sorts_ascending_and_handles_missing_fields() {
        let mut raw = [
            (1766066402000i64, 10.2, 5.0),
            (1766066401000i64, 10.1, 12.0),
        ];
        raw.sort_by_key(|x| x.0);
        assert_eq!(raw[0], (1766066401000, 10.1, 12.0));
        assert_eq!(raw[1], (1766066402000, 10.2, 5.0));
    }

    #[test]
    fn parse_crypto_snapshots_unwraps_object_fallbacks_and_keeps_requested_symbol() {
        let raw = json!({
            "snapshots": {
                "BTC/USD": {
                    "latestTrade": { "t": "2026-12-21T20:00:00Z", "p": 98500.5 },
                    "latestQuote": { "t": "2026-12-21T20:00:01Z", "bp": 98500.0, "bs": 1.2, "ap": 98501.0, "as": 0.8 },
                    "dailyBar": { "o": 97000.0, "h": 99000.0, "l": 96500.0, "c": 98500.5, "v": 120.5 },
                    "prevDailyBar": { "c": 96000.0 }
                },
                "ETH/USD": {
                    "minuteBar": { "c": 3400.25 },
                    "prevDailyBar": { "c": 3300.0 }
                },
                "SOL/USD": {
                    "latestQuote": { "bp": 200.0, "ap": 202.0 }
                }
            }
        });
        let req = vec![
            ("BTCUSD".to_string(), "BTC/USD".to_string()),
            ("ETH/USD".to_string(), "ETH/USD".to_string()),
            ("SOL/USD".to_string(), "SOL/USD".to_string()),
        ];
        let out = parse_crypto_snapshots(&raw, &req, "2026-12-21T20:00:02Z");
        assert_eq!(out.len(), 3);
        assert_eq!(out[0]["symbol"], "BTCUSD");
        assert_eq!(out[0]["feed"], "crypto");
        assert_eq!(out[0]["last"], 98500.5);
        assert_eq!(out[0]["bid"], 98500.0);
        assert_eq!(out[0]["ask"], 98501.0);
        assert_eq!(out[0]["volume"], 120.5);
        assert_eq!(out[1]["symbol"], "ETH/USD");
        assert_eq!(out[1]["last"], 3400.25);
        assert_eq!(out[2]["symbol"], "SOL/USD");
        assert_eq!(out[2]["last"], 201.0);
    }
}
