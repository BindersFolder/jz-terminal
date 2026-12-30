use std::collections::{BTreeSet, HashMap, VecDeque};
use std::io::ErrorKind;
use std::net::{TcpStream, ToSocketAddrs};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tungstenite::Message;
use tungstenite::client::IntoClientRequest as _;

use super::{Client, Result, Site, cents};

const IDLE: Duration = Duration::from_secs(180);
pub const STALE: Duration = Duration::from_secs(15);
const QUIET: Duration = Duration::from_secs(90);
const WANTED_FOR: Duration = Duration::from_secs(60);
const CONNECT_FOR: Duration = Duration::from_secs(10);
const TICK: Duration = Duration::from_secs(1);
/// How long the socket is waited on before a newly wanted market is
/// subscribed: a builder default.
const WAKE: Duration = Duration::from_millis(100);
const BACKOFF_MOST: Duration = Duration::from_secs(120);
const KEEP_INDEX: Duration = Duration::from_secs(3700);

pub(crate) const WS_PATH: &str = "/trade-api/ws/v2";

#[cfg(not(any(test, feature = "fake")))]
pub(crate) fn ws_at(_root: &Path, site: Site) -> String {
    match site {
        Site::Demo => "wss://demo-api.kalshi.co/trade-api/ws/v2",
        Site::Live => "wss://api.elections.kalshi.com/trade-api/ws/v2",
    }
    .into()
}

#[cfg(any(test, feature = "fake"))]
pub(crate) fn ws_at(_root: &Path, _site: Site) -> String {
    "ws://127.0.0.1:9/trade-api/ws/v2".into()
}

/// The perps socket's path, which its handshake signs.
pub(crate) const PERP_WS_PATH: &str = "/trade-api/ws/v2/margin";

#[cfg(not(any(test, feature = "fake")))]
pub(crate) fn perp_ws_at(_root: &Path, site: Site) -> String {
    match site {
        Site::Demo => "wss://external-api-margin-ws.demo.kalshi.co/trade-api/ws/v2/margin",
        Site::Live => "wss://external-api-margin-ws.kalshi.com/trade-api/ws/v2/margin",
    }
    .into()
}

#[cfg(any(test, feature = "fake"))]
pub(crate) fn perp_ws_at(_root: &Path, _site: Site) -> String {
    "ws://127.0.0.1:9/trade-api/ws/v2/margin".into()
}

/// The book's levels shown each side, and the trades kept for the tape.
pub const BOOK_SHOWN: usize = 10;
pub const TAPE_KEPT: usize = 50;

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Quote {
    pub yes_bid: Option<f64>,
    pub yes_ask: Option<f64>,
    pub last: Option<f64>,
    pub bid_dir: i8,
    pub ask_dir: i8,
    pub last_dir: i8,
    pub at: chrono::DateTime<chrono::Utc>,
    pub yes_bid_size: Option<f64>,
    pub yes_ask_size: Option<f64>,
    /// Halved: Kalshi's ticker counts both sides of each contract.
    pub volume: Option<f64>,
    pub open_interest: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Lane {
    Predictions,
    Perps,
}

fn units(v: &Value) -> Option<f64> {
    match v {
        Value::String(s) => s.trim().parse().ok(),
        Value::Number(n) => n.as_f64(),
        _ => None,
    }
}

fn key_of(price: f64) -> i64 {
    (price * 10_000.0).round() as i64
}

/// One market's book, heard as a snapshot and then its changes in order.
#[derive(Clone, Debug, Default)]
struct LiveBook {
    ticker: String,
    sub_id: u64,
    sid: Option<u64>,
    seq: Option<u64>,
    a: std::collections::BTreeMap<i64, f64>,
    b: std::collections::BTreeMap<i64, f64>,
    live: bool,
    resnap: bool,
    asked: Option<Instant>,
    at: Option<chrono::DateTime<chrono::Utc>>,
}

/// How long a snapshot asked for after a missed change is waited for
/// before it is asked for again: a builder default.
const RESNAP_AGAIN: Duration = Duration::from_secs(5);

impl LiveBook {
    fn levels(m: &std::collections::BTreeMap<i64, f64>, high_first: bool) -> Vec<(f64, f64)> {
        let rows = m.iter().map(|(k, n)| (*k as f64 / 10_000.0, *n));
        if high_first {
            rows.rev().take(BOOK_SHOWN).collect()
        } else {
            rows.take(BOOK_SHOWN).collect()
        }
    }

    fn to_json(&self, lane: Lane) -> Value {
        let out = |rows: Vec<(f64, f64)>, cents: bool| -> Vec<Value> {
            rows.into_iter()
                .map(|(p, n)| {
                    let price = if cents {
                        (p * 10_000.0).round() / 100.0
                    } else {
                        p
                    };
                    json!({"price": price, "size": n})
                })
                .collect()
        };
        let mut v = match lane {
            Lane::Predictions => json!({
                "yes": out(Self::levels(&self.a, true), true),
                "no": out(Self::levels(&self.b, true), true),
                "src": "Kalshi's websocket, orderbook_delta channel (a snapshot, then each change in order)",
            }),
            Lane::Perps => json!({
                "bids": out(Self::levels(&self.a, true), false),
                "asks": out(Self::levels(&self.b, false), false),
                "src": "Kalshi's perps websocket, orderbook_delta channel (a snapshot, then each change in order)",
            }),
        };
        v["ticker"] = json!(self.ticker);
        v["live"] = json!(self.live);
        v["at"] = json!(self.at);
        if !self.live {
            v["said"] = json!("book not live");
        }
        v
    }
}

#[derive(Default)]
struct LaneState {
    book_want: Option<String>,
    book: Option<LiveBook>,
    tape_for: Option<(String, u64, Option<u64>)>,
    tapes: HashMap<String, VecDeque<Value>>,
    pending: HashMap<u64, &'static str>,
}

impl LaneState {
    fn clear(&mut self) {
        *self = LaneState::default();
    }

    /// A new connection: its subscriptions start again from none.
    fn clear_book(&mut self) {
        self.book = None;
        self.tape_for = None;
        self.pending.clear();
    }

    /// The commands that bring the socket's book and tape to the market
    /// wanted now: unsubscribe the old, subscribe the new, and ask for a
    /// fresh snapshot after a missed change.
    fn commands(&mut self, wanted: Option<String>, id: &mut u64) -> Vec<Value> {
        let mut out = vec![];
        if self.book.as_ref().map(|b| &b.ticker) != wanted.as_ref() {
            let old: Vec<u64> = self
                .book
                .as_ref()
                .and_then(|b| b.sid)
                .into_iter()
                .chain(self.tape_for.as_ref().and_then(|t| t.2))
                .collect();
            if !old.is_empty() {
                *id += 1;
                out.push(json!({"id": *id, "cmd": "unsubscribe", "params": {"sids": old}}));
            }
            self.book = None;
            self.tape_for = None;
            self.pending.clear();
            if let Some(t) = wanted {
                *id += 1;
                self.pending.insert(*id, "book");
                out.push(json!({"id": *id, "cmd": "subscribe", "params": {"channels": ["orderbook_delta"], "market_ticker": t}}));
                self.book = Some(LiveBook {
                    ticker: t.clone(),
                    sub_id: *id,
                    ..Default::default()
                });
                *id += 1;
                self.pending.insert(*id, "tape");
                out.push(json!({"id": *id, "cmd": "subscribe", "params": {"channels": ["trade"], "market_ticker": t}}));
                self.tape_for = Some((t, *id, None));
            }
        }
        if let Some(b) = self.book.as_mut()
            && !b.live
            && b.seq.is_some()
            && b.asked.is_some_and(|a| a.elapsed() > RESNAP_AGAIN)
        {
            b.resnap = true;
        }
        if let Some(b) = self.book.as_mut()
            && b.resnap
            && let Some(sid) = b.sid
        {
            b.resnap = false;
            b.asked = Some(Instant::now());
            *id += 1;
            out.push(json!({"id": *id, "cmd": "update_subscription",
                "params": {"sids": [sid], "market_tickers": [b.ticker], "action": "get_snapshot"}}));
        }
        out
    }

    fn acked(&mut self, id: u64, sid: u64) {
        match self.pending.remove(&id) {
            Some("book") => {
                if let Some(b) = self.book.as_mut().filter(|b| b.sub_id == id) {
                    b.sid = Some(sid);
                }
            }
            Some("tape") => {
                if let Some(t) = self.tape_for.as_mut().filter(|t| t.1 == id) {
                    t.2 = Some(sid);
                }
            }
            _ => {}
        }
    }

    fn ours(&self, ticker: &str, sid: Option<u64>) -> bool {
        self.book
            .as_ref()
            .is_some_and(|b| b.ticker == ticker && (b.sid.is_none() || b.sid == sid))
    }

    fn snapshot(&mut self, lane: Lane, m: &Value, sid: Option<u64>, seq: Option<u64>) -> bool {
        let t = m["market_ticker"].as_str().unwrap_or("");
        if !self.ours(t, sid) {
            return false;
        }
        let (ka, kb) = match lane {
            Lane::Predictions => ("yes_dollars_fp", "no_dollars_fp"),
            Lane::Perps => ("bid", "ask"),
        };
        let side = |k: &str| -> std::collections::BTreeMap<i64, f64> {
            m[k].as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|l| Some((key_of(units(l.get(0)?)?), units(l.get(1)?)?)))
                        .filter(|(_, n)| *n > 0.0)
                        .collect()
                })
                .unwrap_or_default()
        };
        let Some(b) = self.book.as_mut() else {
            return false;
        };
        b.a = side(ka);
        b.b = side(kb);
        if b.sid.is_none() {
            b.sid = sid;
        }
        b.seq = seq;
        b.live = true;
        b.resnap = false;
        b.asked = None;
        b.at = Some(chrono::Utc::now());
        true
    }

    fn delta(&mut self, lane: Lane, m: &Value, sid: Option<u64>, seq: Option<u64>) -> bool {
        let t = m["market_ticker"].as_str().unwrap_or("");
        if !self.ours(t, sid) {
            return false;
        }
        let Some(b) = self.book.as_mut() else {
            return false;
        };
        let in_order = matches!((b.seq, seq), (Some(was), Some(now)) if now == was + 1);
        if !b.live || !in_order {
            if b.live {
                b.live = false;
                b.resnap = true;
            }
            return true;
        }
        b.seq = seq;
        let (price, change, side) = match lane {
            Lane::Predictions => (&m["price_dollars"], &m["delta_fp"], m["side"].as_str()),
            Lane::Perps => (&m["price"], &m["delta"], m["side"].as_str()),
        };
        let (Some(p), Some(d)) = (units(price), units(change)) else {
            b.live = false;
            b.resnap = true;
            return true;
        };
        let book = match (lane, side) {
            (Lane::Predictions, Some("yes")) | (Lane::Perps, Some("bid")) => &mut b.a,
            (Lane::Predictions, Some("no")) | (Lane::Perps, Some("ask")) => &mut b.b,
            _ => {
                b.live = false;
                b.resnap = true;
                return true;
            }
        };
        let k = key_of(p);
        let n = book.get(&k).copied().unwrap_or(0.0) + d;
        if n > 1e-9 {
            book.insert(k, n);
        } else {
            book.remove(&k);
        }
        b.at = Some(chrono::Utc::now());
        true
    }

    fn heard_trade(&mut self, row: Value) -> bool {
        let Some(t) = row["ticker"].as_str().map(str::to_string) else {
            return false;
        };
        if self.tape_for.as_ref().is_none_or(|x| x.0 != t) {
            return false;
        }
        self.keep_trades(&t, vec![row]);
        true
    }

    fn keep_trades(&mut self, ticker: &str, rows: Vec<Value>) {
        if self.tapes.len() > 20 && !self.tapes.contains_key(ticker) {
            self.tapes.clear();
        }
        let tape = self.tapes.entry(ticker.to_string()).or_default();
        let mut all: Vec<Value> = vec![];
        for r in rows {
            if r["ticker"] != ticker || tape.iter().chain(all.iter()).any(|x| x["id"] == r["id"]) {
                continue;
            }
            all.push(r);
        }
        all.extend(tape.drain(..));
        all.sort_by_key(|x| std::cmp::Reverse(x["at_ms"].as_i64().unwrap_or(0)));
        all.truncate(TAPE_KEPT);
        tape.extend(all);
    }

    fn tape_json(&self, ticker: &str) -> Option<Value> {
        let tape = self.tapes.get(ticker)?;
        Some(json!(tape.iter().collect::<Vec<_>>()))
    }
}

#[derive(Default)]
struct PerpState {
    viewer: Option<Instant>,
    want: HashMap<String, Instant>,
    quotes: HashMap<String, Value>,
    connected: bool,
    heard: Option<Instant>,
    said: Option<String>,
    lane: LaneState,
}

#[derive(Clone, Debug, Default)]
struct Index {
    values: VecDeque<(chrono::DateTime<chrono::Utc>, f64)>,
    dir: i8,
}

#[derive(Default)]
struct State {
    site: Option<Site>,
    viewer: Option<Instant>,
    ticket: Option<String>,
    want: HashMap<String, Instant>,
    heard: Option<Instant>,
    quotes: HashMap<String, Quote>,
    index: HashMap<String, Index>,
    connected: bool,
    said: Option<String>,
    last_message: Option<chrono::DateTime<chrono::Utc>>,
    lane: LaneState,
    perp: PerpState,
}

#[derive(Clone, Default)]
pub struct Feed {
    st: Arc<Mutex<State>>,
    running: Arc<AtomicBool>,
    perp_running: Arc<AtomicBool>,
    seq: Arc<AtomicU64>,
}

fn dir(old: Option<f64>, new: Option<f64>, was: i8) -> i8 {
    match (old, new) {
        (Some(a), Some(b)) if b > a => 1,
        (Some(a), Some(b)) if b < a => -1,
        _ => was,
    }
}

pub fn index_for(ticker: &str) -> Option<&'static str> {
    let t = ticker.to_ascii_uppercase();
    [
        ("KXBTC", "BRTI"),
        ("KXETH", "ETHUSD_RTI"),
        ("KXSOL", "SOLUSD_RTI"),
        ("KXXRP", "XRPUSD_RTI"),
    ]
    .iter()
    .find(|(p, _)| t.starts_with(p))
    .map(|x| x.1)
}

impl Feed {
    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.st.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Moves on each price or index heard and each change of site.
    pub fn seq(&self) -> u64 {
        self.seq.load(Ordering::SeqCst)
    }

    pub fn viewed(&self) {
        self.lock().viewer = Some(Instant::now());
    }

    pub fn want_ticket(&self, ticker: &str) {
        let mut s = self.lock();
        s.ticket = Some(ticker.to_string());
        s.want.insert(ticker.to_string(), Instant::now());
    }

    /// The one market whose book and trades the socket follows: the one
    /// picked, for as long as the page keeps asking for its price.
    pub fn want_book(&self, ticker: &str) {
        if !super::market::ticker_ok(ticker) {
            return;
        }
        let mut s = self.lock();
        s.lane.book_want = Some(ticker.to_string());
        s.want.insert(ticker.to_string(), Instant::now());
    }

    fn book_wanted(&self) -> Option<String> {
        let s = self.lock();
        let t = s.lane.book_want.as_ref()?;
        s.want
            .get(t)
            .is_some_and(|at| at.elapsed() < WANTED_FOR)
            .then(|| t.clone())
    }

    /// Trades read from Kalshi's REST list, kept with those heard live.
    pub fn seed_trades(&self, site: Site, ticker: &str, rows: Vec<Value>) {
        let mut s = self.lock();
        if s.site == Some(site) {
            s.lane.keep_trades(ticker, rows);
            self.seq.fetch_add(1, Ordering::SeqCst);
        }
    }

    pub fn perps_viewed(&self) {
        self.lock().perp.viewer = Some(Instant::now());
    }

    pub fn want_perps(&self, tickers: &[String]) {
        let mut s = self.lock();
        let now = Instant::now();
        for t in tickers.iter().take(200) {
            if super::market::ticker_ok(t) {
                s.perp.want.insert(t.clone(), now);
            }
        }
        s.perp.want.retain(|_, at| at.elapsed() < WANTED_FOR);
        let PerpState { want, quotes, .. } = &mut s.perp;
        quotes.retain(|t, _| want.contains_key(t));
    }

    pub fn want_perp_book(&self, ticker: &str) {
        if !super::market::ticker_ok(ticker) {
            return;
        }
        let mut s = self.lock();
        s.perp.lane.book_want = Some(ticker.to_string());
        s.perp.want.insert(ticker.to_string(), Instant::now());
    }

    fn perp_book_wanted(&self) -> Option<String> {
        let s = self.lock();
        let t = s.perp.lane.book_want.as_ref()?;
        s.perp
            .want
            .get(t)
            .is_some_and(|at| at.elapsed() < WANTED_FOR)
            .then(|| t.clone())
    }

    pub fn seed_perp_trades(&self, site: Site, ticker: &str, rows: Vec<Value>) {
        let mut s = self.lock();
        if s.site == Some(site) {
            s.perp.lane.keep_trades(ticker, rows);
            self.seq.fetch_add(1, Ordering::SeqCst);
        }
    }

    fn perps_needed(&self) -> bool {
        self.lock().perp.viewer.is_some_and(|v| v.elapsed() < IDLE)
    }

    pub fn perp_snapshot(&self, tickers: &[String]) -> Value {
        let s = self.lock();
        let p = &s.perp;
        let now = chrono::Utc::now();
        let quotes: serde_json::Map<String, Value> = tickers
            .iter()
            .filter_map(|t| {
                let mut q = p.quotes.get(t)?.clone();
                let at = q["at"]
                    .as_str()
                    .and_then(|a| chrono::DateTime::parse_from_rfc3339(a).ok());
                let fresh = p.connected
                    && at.is_some_and(|a| (now - a.to_utc()).to_std().unwrap_or_default() < STALE);
                q["fresh"] = json!(fresh);
                Some((t.clone(), q))
            })
            .collect();
        let book = p
            .lane
            .book
            .as_ref()
            .filter(|b| tickers.contains(&b.ticker))
            .map(|b| b.to_json(Lane::Perps));
        let trades = p
            .lane
            .book_want
            .as_ref()
            .filter(|t| tickers.contains(t))
            .and_then(|t| p.lane.tape_json(t).map(|v| (t.clone(), v)));
        json!({
            "connected": p.connected,
            "site": s.site.map(|x| x.dir()),
            "quotes": quotes,
            "book": book,
            "trades": trades.map(|(t, v)| json!({"ticker": t, "rows": v,
                "src": "Kalshi's perps websocket, trade channel, after GET /margin/trades"})),
            "said": p.said,
            "src": "Kalshi's perps websocket (ticker channel), listen only",
        })
    }

    /// An index's values as heard, at most one a second (the last of each),
    /// for as long as they are kept.
    pub fn index_history(&self, id: &str) -> Value {
        let s = self.lock();
        let mut points: Vec<(i64, f64)> = vec![];
        if let Some(ix) = s.index.get(id) {
            for (at, v) in &ix.values {
                let sec = at.timestamp();
                match points.last_mut() {
                    Some(p) if p.0 == sec => p.1 = *v,
                    _ => points.push((sec, *v)),
                }
            }
        }
        let since = points.first().map(|p| p.0);
        json!({
            "site": s.site.map(|x| x.dir()),
            "id": id,
            "points": points.iter().map(|(t, v)| json!([t, v])).collect::<Vec<_>>(),
            "since": since,
            "connected": s.connected,
            "src": "Kalshi's websocket, cfbenchmarks_value channel, as this program heard it (kept in memory about an hour)",
        })
    }

    pub fn want(&self, tickers: &[String]) {
        let mut s = self.lock();
        let now = Instant::now();
        for t in tickers.iter().take(200) {
            if super::market::ticker_ok(t) {
                s.want.insert(t.clone(), now);
            }
        }
        s.want.retain(|_, at| at.elapsed() < WANTED_FOR);
        let State { want, quotes, .. } = &mut *s;
        quotes.retain(|t, _| want.contains_key(t));
    }

    fn wanted(&self) -> BTreeSet<String> {
        self.lock()
            .want
            .iter()
            .filter(|(_, at)| at.elapsed() < WANTED_FOR)
            .map(|(t, _)| t.clone())
            .collect()
    }

    fn needed(&self, stops: bool) -> bool {
        stops || self.lock().viewer.is_some_and(|v| v.elapsed() < IDLE)
    }

    pub fn snapshot(&self, tickers: &[String]) -> Value {
        let s = self.lock();
        let now = chrono::Utc::now();
        let fresh = |at: chrono::DateTime<chrono::Utc>| {
            s.connected && (now - at).to_std().unwrap_or_default() < STALE
        };
        let heard = s.connected && s.heard.is_some_and(|h| h.elapsed() < STALE * 2);
        let quotes: serde_json::Map<String, Value> = tickers
            .iter()
            .filter_map(|t| {
                s.quotes.get(t).map(|q| {
                    let mut v = json!(q);
                    v["live"] = json!(fresh(q.at) || heard);
                    v["fresh"] = json!(fresh(q.at));
                    (t.clone(), v)
                })
            })
            .collect();
        let mut index = serde_json::Map::new();
        for id in tickers.iter().filter_map(|t| index_for(t)) {
            if let Some(ix) = s.index.get(id)
                && let Some((at, v)) = ix.values.back()
            {
                let ago = |secs: i64| {
                    ix.values
                        .iter()
                        .rev()
                        .find(|(t, _)| (*at - *t).num_seconds() >= secs)
                        .map(|(_, old)| v - old)
                };
                index.insert(
                    id.to_string(),
                    json!({"value": v, "dir": ix.dir, "change_1m": ago(60), "change_1h": ago(3600),
                        "at": at, "live": fresh(*at)}),
                );
            }
        }
        let book = s
            .lane
            .book
            .as_ref()
            .filter(|b| tickers.contains(&b.ticker))
            .map(|b| b.to_json(Lane::Predictions));
        let trades = s
            .lane
            .book_want
            .as_ref()
            .filter(|t| tickers.contains(t))
            .and_then(|t| s.lane.tape_json(t).map(|v| (t.clone(), v)))
            .map(|(t, v)| {
                json!({"ticker": t, "rows": v,
                    "src": "Kalshi's websocket, trade channel, after GET /markets/trades"})
            });
        json!({
            "connected": s.connected,
            "site": s.site.map(|x| x.dir()),
            "quotes": quotes,
            "book": book,
            "trades": trades,
            "index": index,
            "last_message": s.last_message,
            "said": s.said,
            "src": "Kalshi's websocket (ticker and cfbenchmarks_value channels), listen only",
        })
    }

    fn to_site(&self, site: Site) {
        let mut s = self.lock();
        if s.site != Some(site) {
            s.quotes.clear();
            s.index.clear();
            s.connected = false;
            s.lane.clear();
            s.perp.quotes.clear();
            s.perp.connected = false;
            s.perp.lane.clear();
            self.seq.fetch_add(1, Ordering::SeqCst);
        }
        s.site = Some(site);
    }

    /// The perps socket: opened while the perps tab is read, listen only.
    /// A refusal here is said in Kalshi's words and never marks the key.
    pub fn ensure_perps(&self, root: &Path, site: Site) {
        self.to_site(site);
        if !self.perps_needed() || self.perp_running.swap(true, Ordering::SeqCst) {
            return;
        }
        let me = self.clone();
        let root = root.to_path_buf();
        let spawned = std::thread::Builder::new()
            .name("kalshi-perps-feed".into())
            .spawn(move || {
                let mut wait = Duration::from_secs(2);
                while me.perps_needed() && me.lock().site == Some(site) {
                    let t0 = Instant::now();
                    let r = Client::open(&root, site).and_then(|c| {
                        me.perp_session(
                            site,
                            &perp_ws_at(&root, site),
                            c.ws_headers_at(PERP_WS_PATH),
                            QUIET,
                            &|| me.perps_needed() && me.lock().site == Some(site),
                        )
                    });
                    me.lock().perp.connected = false;
                    if let Err(e) = r {
                        me.lock().perp.said = Some(e);
                    }
                    if t0.elapsed() > Duration::from_secs(60) {
                        wait = Duration::from_secs(2);
                    }
                    let until = Instant::now() + wait;
                    while Instant::now() < until && me.perps_needed() {
                        std::thread::sleep(TICK);
                    }
                    wait = (wait * 2).min(BACKOFF_MOST);
                }
                me.perp_running.store(false, Ordering::SeqCst);
            });
        if spawned.is_err() {
            self.perp_running.store(false, Ordering::SeqCst);
        }
    }

    pub fn ensure(&self, root: &Path, site: Site, stops: bool) {
        self.to_site(site);
        if !self.needed(stops) || self.running.swap(true, Ordering::SeqCst) {
            return;
        }
        let me = self.clone();
        let root = root.to_path_buf();
        let spawned = std::thread::Builder::new()
            .name("kalshi-feed".into())
            .spawn(move || {
                let mut wait = Duration::from_secs(2);
                while me.needed(stops) && me.lock().site == Some(site) {
                    let t0 = Instant::now();
                    let r = Client::open(&root, site).and_then(|c| {
                        me.session(site, &ws_at(&root, site), c.ws_headers(), QUIET, &|| {
                            me.needed(stops) && me.lock().site == Some(site)
                        })
                    });
                    me.lock().connected = false;
                    if let Err(e) = r {
                        me.lock().said = Some(e);
                    }
                    if t0.elapsed() > Duration::from_secs(60) {
                        wait = Duration::from_secs(2);
                    }
                    let until = Instant::now() + wait;
                    while Instant::now() < until && me.needed(stops) {
                        std::thread::sleep(TICK);
                    }
                    wait = (wait * 2).min(BACKOFF_MOST);
                }
                me.running.store(false, Ordering::SeqCst);
            });
        if spawned.is_err() {
            self.running.store(false, Ordering::SeqCst);
        }
    }

    pub(crate) fn session(
        &self,
        site: Site,
        url: &str,
        headers: Vec<(&'static str, String)>,
        quiet: Duration,
        keep: &dyn Fn() -> bool,
    ) -> Result<()> {
        let mut ws = connect(url, headers, "the websocket", &|code, words| {
            if code == 401 || code == 403 {
                super::note_refused(site, words);
            }
        })?;
        {
            let mut s = self.lock();
            if s.site != Some(site) {
                return Ok(());
            }
            s.connected = true;
            s.said = None;
            s.heard = Some(Instant::now());
        }
        let mut heard = Instant::now();
        let mut subscribed: BTreeSet<String> = BTreeSet::new();
        let mut indexes: BTreeSet<&'static str> = BTreeSet::new();
        let mut id = 0;
        self.lock().lane.clear_book();
        while keep() {
            let want = self.wanted();
            if subscribed.len() > 2 * want.len() + 100 {
                break;
            }
            let new: Vec<String> = want.difference(&subscribed).cloned().collect();
            if !new.is_empty() {
                id += 1;
                let cmd = json!({"id": id, "cmd": "subscribe", "params": {"channels": ["ticker"], "market_tickers": new}});
                ws.send(Message::Text(cmd.to_string()))
                    .map_err(|_| "the websocket closed".to_string())?;
                subscribed.extend(new);
            }
            let ix: Vec<&'static str> = want
                .iter()
                .filter_map(|t| index_for(t))
                .filter(|i| !indexes.contains(i))
                .collect();
            if !ix.is_empty() {
                id += 1;
                let cmd = json!({"id": id, "cmd": "subscribe", "params": {"channels": ["cfbenchmarks_value"], "index_ids": ix}});
                ws.send(Message::Text(cmd.to_string()))
                    .map_err(|_| "the websocket closed".to_string())?;
                indexes.extend(ix);
            }
            let book = self.book_wanted();
            let cmds = self.lock().lane.commands(book, &mut id);
            for cmd in cmds {
                ws.send(Message::Text(cmd.to_string()))
                    .map_err(|_| "the websocket closed".to_string())?;
            }
            let got = read_one(&mut ws, &mut heard, quiet, "the websocket")?;
            self.lock().heard = Some(heard);
            if let Some(v) = got {
                self.take_for(site, &v);
            }
        }
        let _ = ws.close(None);
        let _ = ws.flush();
        Ok(())
    }

    pub(crate) fn perp_session(
        &self,
        site: Site,
        url: &str,
        headers: Vec<(&'static str, String)>,
        quiet: Duration,
        keep: &dyn Fn() -> bool,
    ) -> Result<()> {
        let mut ws = connect(url, headers, "the perps websocket", &|_, _| {})?;
        {
            let mut s = self.lock();
            if s.site != Some(site) {
                return Ok(());
            }
            s.perp.connected = true;
            s.perp.said = None;
            s.perp.heard = Some(Instant::now());
            s.perp.lane.clear_book();
        }
        let mut heard = Instant::now();
        let mut subscribed: BTreeSet<String> = BTreeSet::new();
        let mut id = 0;
        while keep() {
            let want: BTreeSet<String> = {
                let s = self.lock();
                s.perp
                    .want
                    .iter()
                    .filter(|(_, at)| at.elapsed() < WANTED_FOR)
                    .map(|(t, _)| t.clone())
                    .collect()
            };
            if subscribed.len() > 2 * want.len() + 100 {
                break;
            }
            let new: Vec<String> = want.difference(&subscribed).cloned().collect();
            if !new.is_empty() {
                id += 1;
                let cmd = json!({"id": id, "cmd": "subscribe", "params": {"channels": ["ticker"], "market_tickers": new}});
                ws.send(Message::Text(cmd.to_string()))
                    .map_err(|_| "the perps websocket closed".to_string())?;
                subscribed.extend(new);
            }
            let book = self.perp_book_wanted();
            let cmds = self.lock().perp.lane.commands(book, &mut id);
            for cmd in cmds {
                ws.send(Message::Text(cmd.to_string()))
                    .map_err(|_| "the perps websocket closed".to_string())?;
            }
            let got = read_one(&mut ws, &mut heard, quiet, "the perps websocket")?;
            let same = {
                let mut s = self.lock();
                s.perp.heard = Some(heard);
                s.site == Some(site)
            };
            if let (Some(v), true) = (got, same) {
                self.take_lane(Lane::Perps, &v);
            }
        }
        let _ = ws.close(None);
        let _ = ws.flush();
        Ok(())
    }

    pub(crate) fn take_for(&self, site: Site, v: &Value) {
        if self.lock().site == Some(site) {
            self.take(v);
        }
    }
}

type Socket = tungstenite::WebSocket<tungstenite::stream::MaybeTlsStream<TcpStream>>;

/// Opens a signed socket; `refused` hears a refusal's HTTP code and words.
fn connect(
    url: &str,
    headers: Vec<(&'static str, String)>,
    what: &str,
    refused: &dyn Fn(u16, &str),
) -> Result<Socket> {
    {
        let mut req = url
            .into_client_request()
            .map_err(|_| "the websocket address is not right".to_string())?;
        for (k, v) in headers {
            req.headers_mut().insert(
                k,
                v.parse()
                    .map_err(|_| "a websocket header is not right".to_string())?,
            );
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
        let addr = (host.as_str(), port)
            .to_socket_addrs()
            .ok()
            .and_then(|mut a| a.next())
            .ok_or("Kalshi's websocket address could not be found")?;
        let tcp = TcpStream::connect_timeout(&addr, CONNECT_FOR)
            .map_err(|e| format!("Kalshi's websocket did not answer ({:?})", e.kind()))?;
        let _ = tcp.set_read_timeout(Some(CONNECT_FOR));
        let _ = tcp.set_write_timeout(Some(CONNECT_FOR));
        let probe = tcp
            .try_clone()
            .map_err(|_| "the websocket could not be set up".to_string())?;
        let (ws, _) = tungstenite::client_tls(req, tcp).map_err(|e| match e {
            tungstenite::HandshakeError::Failure(tungstenite::Error::Http(r)) => {
                let code = r.status().as_u16();
                let words = format!("Kalshi refused {what} (HTTP {code})");
                refused(code, &words);
                words
            }
            _ => format!("{what} handshake did not finish"),
        })?;
        let _ = probe.set_read_timeout(Some(WAKE));
        Ok(ws)
    }
}

/// One read of the socket: a message, or nothing within the wake; an error
/// when it closed or went quiet past `quiet`.
fn read_one(
    ws: &mut Socket,
    heard: &mut Instant,
    quiet: Duration,
    what: &str,
) -> Result<Option<Value>> {
    let got = ws.read();
    if got.is_ok() {
        *heard = Instant::now();
    }
    match got {
        Ok(Message::Text(t)) => Ok(serde_json::from_str::<Value>(&t).ok()),
        Ok(Message::Close(_)) => Err(format!("Kalshi closed {what}")),
        Ok(_) => Ok(None),
        Err(tungstenite::Error::Io(e))
            if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) =>
        {
            if heard.elapsed() > quiet {
                let w = what.strip_prefix("the ").unwrap_or(what);
                return Err(format!("Kalshi's {w} went quiet; it is opened again"));
            }
            let _ = ws.flush();
            Ok(None)
        }
        Err(_) => Err(format!("{what} closed")),
    }
}

fn perp_quote(m: &Value, now: chrono::DateTime<chrono::Utc>) -> Value {
    let p = |v: &Value| units(v).filter(|x| *x > 0.0 && *x < 1e12);
    json!({
        "price": p(&m["price"]),
        "bid": p(&m["bid"]),
        "ask": p(&m["ask"]),
        "bid_size": units(&m["bid_size_fp"]),
        "ask_size": units(&m["ask_size_fp"]),
        "volume_24h": units(&m["volume_24h"]),
        "volume_24h_usd": units(&m["volume_24h_notional_value_dollars"]),
        "open_interest": units(&m["open_interest"]),
        "open_interest_usd": units(&m["open_interest_notional_value_dollars"]),
        "reference_price": p(&m["reference_price"]["price"]),
        "settlement_mark": p(&m["settlement_mark_price"]["price"]),
        "liquidation_mark": p(&m["liquidation_mark_price"]["price"]),
        "funding": m["funding_rate"]["rate"].as_f64().map(|r| json!({
            "rate": r,
            "next": m["funding_rate"]["next_funding_time_ms"].as_i64()
                .and_then(chrono::DateTime::from_timestamp_millis)
                .map(|t| t.to_rfc3339()),
        })),
        "at": now.to_rfc3339(),
    })
}

impl Feed {
    fn take_lane(&self, lane: Lane, v: &Value) {
        if lane == Lane::Predictions {
            return self.take(v);
        }
        let now = chrono::Utc::now();
        let m = &v["msg"];
        let sid = v["sid"].as_u64();
        let seq = v["seq"].as_u64();
        let mut s = self.lock();
        let moved = match v["type"].as_str().unwrap_or("") {
            "ticker" => match m["market_ticker"].as_str() {
                Some(t) if s.perp.want.contains_key(t) => {
                    s.perp.quotes.insert(t.to_string(), perp_quote(m, now));
                    true
                }
                _ => false,
            },
            "subscribed" => {
                if let (Some(id), Some(sid)) = (v["id"].as_u64(), m["sid"].as_u64()) {
                    s.perp.lane.acked(id, sid);
                }
                false
            }
            "orderbook_snapshot" => s.perp.lane.snapshot(Lane::Perps, m, sid, seq),
            "orderbook_delta" => s.perp.lane.delta(Lane::Perps, m, sid, seq),
            "trade" => super::chart::trade_row(m, true).is_some_and(|r| s.perp.lane.heard_trade(r)),
            "error" => {
                s.perp.said = Some(format!(
                    "Kalshi's perps websocket said error {}",
                    m["code"].as_i64().unwrap_or(0)
                ));
                false
            }
            _ => false,
        };
        if moved {
            self.seq.fetch_add(1, Ordering::SeqCst);
        }
    }

    pub(crate) fn take(&self, v: &Value) {
        let now = chrono::Utc::now();
        let m = &v["msg"];
        let mut s = self.lock();
        s.last_message = Some(now);
        let (sid, seq) = (v["sid"].as_u64(), v["seq"].as_u64());
        match v["type"].as_str().unwrap_or("") {
            "subscribed" => {
                if let (Some(id), Some(sid)) = (v["id"].as_u64(), m["sid"].as_u64()) {
                    s.lane.acked(id, sid);
                }
            }
            "orderbook_snapshot" => {
                if s.lane.snapshot(Lane::Predictions, m, sid, seq) {
                    self.seq.fetch_add(1, Ordering::SeqCst);
                }
            }
            "orderbook_delta" => {
                if s.lane.delta(Lane::Predictions, m, sid, seq) {
                    self.seq.fetch_add(1, Ordering::SeqCst);
                }
            }
            "trade" => {
                if super::chart::trade_row(m, false).is_some_and(|r| s.lane.heard_trade(r)) {
                    self.seq.fetch_add(1, Ordering::SeqCst);
                }
            }
            "ticker" => {
                let Some(t) = m["market_ticker"].as_str() else {
                    return;
                };
                let price = |k: &str| cents(&m[k]).filter(|c| *c > 0.0 && *c < 100.0);
                let (bid, ask, last) = (
                    price("yes_bid_dollars"),
                    price("yes_ask_dollars"),
                    price("price_dollars"),
                );
                let old = s.quotes.get(t).cloned();
                let q = Quote {
                    yes_bid: bid,
                    yes_ask: ask,
                    last,
                    bid_dir: dir(
                        old.as_ref().and_then(|o| o.yes_bid),
                        bid,
                        old.as_ref().map_or(0, |o| o.bid_dir),
                    ),
                    ask_dir: dir(
                        old.as_ref().and_then(|o| o.yes_ask),
                        ask,
                        old.as_ref().map_or(0, |o| o.ask_dir),
                    ),
                    last_dir: dir(
                        old.as_ref().and_then(|o| o.last),
                        last,
                        old.as_ref().map_or(0, |o| o.last_dir),
                    ),
                    at: now,
                    yes_bid_size: units(&m["yes_bid_size_fp"]),
                    yes_ask_size: units(&m["yes_ask_size_fp"]),
                    volume: units(&m["volume_fp"]).map(|x| x / 2.0),
                    open_interest: units(&m["open_interest_fp"]).map(|x| x / 2.0),
                };
                s.quotes.insert(t.to_string(), q);
                self.seq.fetch_add(1, Ordering::SeqCst);
            }
            "cfbenchmarks_value" => {
                let Some(id) = m["index_id"].as_str() else {
                    return;
                };
                let data: Value = m["data"]
                    .as_str()
                    .and_then(|d| serde_json::from_str(d).ok())
                    .unwrap_or_else(|| m["data"].clone());
                let Some(val) = (match &data["value"] {
                    Value::String(x) => x.parse::<f64>().ok(),
                    x => x.as_f64(),
                }) else {
                    return;
                };
                let ix = s.index.entry(id.to_string()).or_default();
                let before = ix.values.back().map(|x| x.1);
                ix.dir = dir(before, Some(val), ix.dir);
                ix.values.push_back((now, val));
                while ix
                    .values
                    .front()
                    .is_some_and(|(t, _)| (now - *t).to_std().unwrap_or_default() > KEEP_INDEX)
                {
                    ix.values.pop_front();
                }
                self.seq.fetch_add(1, Ordering::SeqCst);
            }
            "error" => {
                s.said = Some(format!(
                    "Kalshi's websocket said error {}",
                    m["code"].as_i64().unwrap_or(0)
                ));
            }
            _ => {}
        }
    }

    #[cfg(any(test, feature = "fake"))]
    pub fn hear_for_tests(&self, site: Site, v: &Value) {
        self.lock().site = Some(site);
        self.take(v);
    }

    /// The markets whose live books are followed now: predictions, perps.
    #[cfg(any(test, feature = "fake"))]
    pub fn books_wanted_for_tests(&self) -> (Option<String>, Option<String>) {
        (self.book_wanted(), self.perp_book_wanted())
    }

    #[cfg(any(test, feature = "fake"))]
    pub fn age_wants_for_tests(&self, secs: u64) {
        let d = Duration::from_secs(secs);
        let mut g = self.lock();
        let s = &mut *g;
        for at in s.want.values_mut().chain(s.perp.want.values_mut()) {
            *at = at.checked_sub(d).unwrap_or(*at);
        }
    }

    #[cfg(any(test, feature = "fake"))]
    pub fn hear_perps_for_tests(&self, site: Site, v: &Value) {
        self.lock().site = Some(site);
        self.lock().perp.connected = true;
        self.take_lane(Lane::Perps, v);
    }

    #[cfg(test)]
    pub(crate) fn age_index(&self, id: &str, secs: i64) {
        let mut s = self.lock();
        if let Some(ix) = s.index.get_mut(id) {
            for v in ix.values.iter_mut() {
                v.0 -= chrono::Duration::seconds(secs);
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn set_connected(&self, on: bool) {
        self.lock().connected = on;
    }

    #[cfg(test)]
    fn age(&self, ticker: &str, quote_secs: i64, heard_secs: Option<u64>, asked_secs: u64) {
        let mut s = self.lock();
        let ago = |secs: u64| Instant::now().checked_sub(Duration::from_secs(secs));
        if let Some(q) = s.quotes.get_mut(ticker) {
            q.at -= chrono::Duration::seconds(quote_secs);
        }
        s.heard = heard_secs.and_then(ago);
        if let Some(at) = ago(asked_secs) {
            s.want.insert(ticker.to_string(), at);
        }
    }
}

impl Client {
    pub(crate) fn ws_headers(&self) -> Vec<(&'static str, String)> {
        self.ws_headers_at(WS_PATH)
    }

    pub(crate) fn ws_headers_at(&self, path: &str) -> Vec<(&'static str, String)> {
        let ts = chrono::Utc::now().timestamp_millis();
        let sig = self.key.signer.sign(&super::sign_text(ts, "GET", path));
        vec![
            ("KALSHI-ACCESS-KEY", self.key.id.clone()),
            ("KALSHI-ACCESS-SIGNATURE", sig),
            ("KALSHI-ACCESS-TIMESTAMP", ts.to_string()),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    #[test]
    fn the_count_moves_with_each_price_heard_and_not_with_anything_else() {
        let f = Feed::default();
        let tick = json!({"type": "ticker", "sid": 1, "msg": {"market_ticker": "KXA-1", "yes_bid_dollars": "0.4000", "yes_ask_dollars": "0.4200", "price_dollars": "0.4100"}});
        f.take(&tick);
        assert_eq!(f.seq(), 1);
        f.take(&json!({"type": "subscribed", "msg": {}}));
        f.take(&json!({"type": "ticker", "msg": {}}));
        assert_eq!(f.seq(), 1);
        f.take(&json!({"type": "cfbenchmarks_value", "msg": {"index_id": "BRTI", "data": {"value": "60000.00"}}}));
        assert_eq!(f.seq(), 2);
    }

    #[test]
    fn an_index_history_keeps_one_value_a_second_oldest_first_for_its_own_id() {
        let f = Feed::default();
        let idx = |id: &str, v: &str| json!({"type": "cfbenchmarks_value", "msg": {"index_id": id, "data": {"value": v}}});
        assert!(
            f.index_history("BRTI")["points"]
                .as_array()
                .unwrap()
                .is_empty()
        );
        assert!(f.index_history("BRTI")["since"].is_null());
        f.take(&idx("BRTI", "60000.00"));
        f.age_index("BRTI", 120);
        f.take(&idx("BRTI", "60100.00"));
        f.take(&idx("BRTI", "60200.00"));
        f.take(&idx("ETHUSD_RTI", "3000.00"));
        let h = f.index_history("BRTI");
        let pts = h["points"].as_array().unwrap();
        assert!(pts.len() == 2 || pts.len() == 3, "{h}");
        assert_eq!(pts[0][1].as_f64(), Some(60000.0));
        assert_eq!(pts.last().unwrap()[1].as_f64(), Some(60200.0));
        assert!(pts[0][0].as_i64() < pts[1][0].as_i64(), "{h}");
        assert_eq!(h["since"], pts[0][0]);
        assert_eq!(h["id"], "BRTI");
        assert!(h["src"].as_str().unwrap().contains("cfbenchmarks_value"));
        assert_eq!(
            f.index_history("ETHUSD_RTI")["points"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
    }

    #[test]
    fn prices_move_with_an_arrow_and_an_index_keeps_its_minute_and_hour() {
        let f = Feed::default();
        f.set_connected(true);
        let tick = |bid: &str, ask: &str, last: &str| json!({"type": "ticker", "sid": 1, "msg": {"market_ticker": "KXBTCD-T60000", "yes_bid_dollars": bid, "yes_ask_dollars": ask, "price_dollars": last, "ts_ms": 1}});
        f.take(&tick("0.4000", "0.4200", "0.4100"));
        f.take(&tick("0.4300", "0.4200", "0.3900"));
        let idx = |v: &str| json!({"type": "cfbenchmarks_value", "sid": 2, "seq": 1, "msg": {"index_id": "BRTI", "received_at": 1, "data": format!("{{\"type\":\"value\",\"id\":\"BRTI\",\"time\":1,\"value\":\"{v}\"}}")}});
        f.take(&idx("60000.00"));
        f.age_index("BRTI", 3600);
        f.take(&idx("60100.00"));
        f.age_index("BRTI", 60);
        f.take(&idx("60050.00"));
        let s = f.snapshot(&["KXBTCD-T60000".into()]);
        let q = &s["quotes"]["KXBTCD-T60000"];
        assert_eq!(
            (q["yes_bid"].as_f64(), q["bid_dir"].as_i64()),
            (Some(43.0), Some(1))
        );
        assert_eq!(
            (q["ask_dir"].as_i64(), q["last_dir"].as_i64()),
            (Some(0), Some(-1))
        );
        assert_eq!(q["live"], true);
        let i = &s["index"]["BRTI"];
        assert_eq!(i["value"].as_f64(), Some(60050.0));
        assert_eq!(i["dir"].as_i64(), Some(-1));
        assert_eq!(i["change_1m"].as_f64(), Some(-50.0));
        assert_eq!(i["change_1h"].as_f64(), Some(50.0));
        f.set_connected(false);
        assert_eq!(
            f.snapshot(&["KXBTCD-T60000".into()])["quotes"]["KXBTCD-T60000"]["live"],
            false
        );
        assert_eq!(index_for("kxbtc-25dec"), Some("BRTI"));
        assert_eq!(index_for("KXFED-25DEC"), None);
    }

    #[allow(clippy::result_large_err)]
    #[test]
    fn a_session_signs_the_handshake_subscribes_and_reads_prices() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("ws://{}/trade-api/ws/v2", l.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (tcp, _) = l.accept().unwrap();
            let mut seen = vec![];
            let mut ws = tungstenite::accept_hdr(
                tcp,
                |r: &tungstenite::handshake::server::Request,
                 resp: tungstenite::handshake::server::Response| {
                    for h in [
                        "KALSHI-ACCESS-KEY",
                        "KALSHI-ACCESS-SIGNATURE",
                        "KALSHI-ACCESS-TIMESTAMP",
                    ] {
                        assert!(r.headers().contains_key(h), "{h}");
                    }
                    Ok(resp)
                },
            )
            .unwrap();
            for _ in 0..2 {
                if let Message::Text(t) = ws.read().unwrap() {
                    seen.push(serde_json::from_str::<Value>(&t).unwrap());
                }
            }
            ws.send(Message::Text(
                json!({"type": "subscribed", "id": 1, "msg": {"channel": "ticker", "sid": 1}})
                    .to_string(),
            ))
            .unwrap();
            ws.send(Message::Text(json!({"type": "ticker", "sid": 1, "msg": {"market_ticker": "KXBTCD-T1", "yes_bid_dollars": "0.5500", "yes_ask_dollars": "0.5700", "price_dollars": "0.5600"}}).to_string())).unwrap();
            ws.send(Message::Text(json!({"type": "cfbenchmarks_value", "sid": 2, "msg": {"index_id": "BRTI", "data": "{\"value\":\"91000.5\"}"}}).to_string())).unwrap();
            std::thread::sleep(Duration::from_millis(300));
            ws.close(None).ok();
            let _ = ws.flush();
            seen
        });
        let f = Feed::default();
        f.lock().site = Some(Site::Demo);
        f.want(&["KXBTCD-T1".into()]);
        let headers = vec![
            ("KALSHI-ACCESS-KEY", "id".to_string()),
            ("KALSHI-ACCESS-SIGNATURE", "sig".to_string()),
            ("KALSHI-ACCESS-TIMESTAMP", "1".to_string()),
        ];
        let deadline = Instant::now() + Duration::from_secs(10);
        let r = f.session(Site::Demo, &url, headers, QUIET, &|| {
            Instant::now() < deadline
        });
        assert!(r.is_err(), "the fake closed it");
        let seen = server.join().unwrap();
        assert_eq!(seen[0]["cmd"], "subscribe");
        assert_eq!(seen[0]["params"]["channels"][0], "ticker");
        assert_eq!(seen[0]["params"]["market_tickers"][0], "KXBTCD-T1");
        assert_eq!(seen[1]["params"]["index_ids"][0], "BRTI");
        f.set_connected(true);
        let s = f.snapshot(&["KXBTCD-T1".into()]);
        assert_eq!(s["quotes"]["KXBTCD-T1"]["yes_ask"].as_f64(), Some(57.0));
        assert_eq!(s["index"]["BRTI"]["value"].as_f64(), Some(91000.5));
    }

    #[test]
    fn a_site_change_drops_the_old_sites_prices_and_its_late_ticks() {
        let f = Feed::default();
        f.lock().site = Some(Site::Demo);
        f.set_connected(true);
        let tick = json!({"type": "ticker", "msg": {"market_ticker": "KXA", "yes_bid_dollars": "0.4000", "yes_ask_dollars": "0.4200"}});
        f.take_for(Site::Demo, &tick);
        assert!(f.snapshot(&["KXA".into()])["quotes"]["KXA"].is_object());
        f.ensure(Path::new("/nonexistent"), Site::Live, false);
        assert!(f.snapshot(&["KXA".into()])["quotes"]["KXA"].is_null());
        assert_eq!(f.snapshot(&[])["connected"], false);
        f.take_for(Site::Demo, &tick);
        assert!(f.snapshot(&["KXA".into()])["quotes"]["KXA"].is_null());
    }

    #[test]
    fn a_quiet_markets_price_stays_live_while_the_connection_is_heard() {
        let f = Feed::default();
        f.set_connected(true);
        let tick = json!({"type": "ticker", "msg": {"market_ticker": "KXQ", "yes_bid_dollars": "0.4000", "yes_ask_dollars": "0.4200"}});
        f.want(&["KXQ".into()]);
        f.take(&tick);
        let live = |f: &Feed| f.snapshot(&["KXQ".into()])["quotes"]["KXQ"]["live"].clone();
        let fresh = |f: &Feed| f.snapshot(&["KXQ".into()])["quotes"]["KXQ"]["fresh"].clone();
        assert_eq!(fresh(&f), true);
        f.age("KXQ", 60, Some(5), 0);
        assert_eq!(live(&f), true);
        assert_eq!(fresh(&f), false);
        f.age("KXQ", 0, Some(40), 0);
        assert_eq!(live(&f), false);
        f.age("KXQ", 0, None, 0);
        assert_eq!(live(&f), false);
        f.age("KXQ", 0, Some(1), 61);
        f.want(&["KXOTHER".into()]);
        assert!(f.snapshot(&["KXQ".into()])["quotes"]["KXQ"].is_null());
        assert_eq!(f.wanted().into_iter().collect::<Vec<_>>(), vec!["KXOTHER"]);
    }

    #[allow(clippy::result_large_err)]
    #[test]
    fn a_connection_that_goes_quiet_ends_and_a_refused_sign_in_marks_the_key() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("ws://{}/trade-api/ws/v2", l.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (tcp, _) = l.accept().unwrap();
            let ws = tungstenite::accept(tcp).unwrap();
            std::thread::sleep(Duration::from_secs(4));
            drop(ws);
        });
        let f = Feed::default();
        f.lock().site = Some(Site::Demo);
        let deadline = Instant::now() + Duration::from_secs(20);
        let r = f.session(Site::Demo, &url, vec![], Duration::from_secs(1), &|| {
            Instant::now() < deadline
        });
        assert_eq!(
            r.err().as_deref(),
            Some("Kalshi's websocket went quiet; it is opened again")
        );
        assert!(Instant::now() < deadline - Duration::from_secs(10));
        server.join().unwrap();
        let _one = crate::REFUSED_TESTS
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("ws://{}/trade-api/ws/v2", l.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (tcp, _) = l.accept().unwrap();
            let _ = tungstenite::accept_hdr(
                tcp,
                |_: &tungstenite::handshake::server::Request,
                 _: tungstenite::handshake::server::Response| {
                    Err(tungstenite::http::Response::builder()
                        .status(401)
                        .body(None)
                        .unwrap())
                },
            );
        });
        let r = f.session(Site::Demo, &url, vec![], QUIET, &|| true);
        server.join().unwrap();
        assert_eq!(
            r.err().as_deref(),
            Some("Kalshi refused the websocket (HTTP 401)")
        );
        let d = tempfile::tempdir().unwrap();
        let st = store::Store::open(&d.path().join("s.db")).unwrap();
        assert_eq!(
            crate::mark_refusals(d.path(), &st).as_deref(),
            Some("Kalshi refused the websocket (HTTP 401)")
        );
    }

    #[test]
    fn the_ticker_keeps_sizes_and_halves_volume_and_open_interest_to_match_rest() {
        let f = Feed::default();
        f.set_connected(true);
        f.take(&json!({"type": "ticker", "sid": 11, "msg": {"market_id": "9b0f", "market_ticker": "FED-23DEC-T3.00",
            "price_dollars": "0.4800", "yes_bid_dollars": "0.4500", "yes_ask_dollars": "0.5300", "volume_fp": "33896.00",
            "open_interest_fp": "20422.00", "dollar_volume": 16948, "dollar_open_interest": 10211, "yes_bid_size_fp": "300.00",
            "yes_ask_size_fp": "150.00", "last_trade_size_fp": "25.00", "ts_ms": 1669149841000i64}}));
        let q = &f.snapshot(&["FED-23DEC-T3.00".into()])["quotes"]["FED-23DEC-T3.00"];
        assert_eq!(
            (q["yes_bid_size"].as_f64(), q["yes_ask_size"].as_f64()),
            (Some(300.0), Some(150.0))
        );
        assert_eq!(
            (q["volume"].as_f64(), q["open_interest"].as_f64()),
            (Some(16948.0), Some(10211.0))
        );
    }

    fn asks(f: &Feed, id: &mut u64) -> Vec<Value> {
        let wanted = f.book_wanted();
        f.lock().lane.commands(wanted, id)
    }

    fn book_feed(t: &str) -> (Feed, u64) {
        let f = Feed::default();
        f.lock().site = Some(Site::Demo);
        f.want_book(t);
        let mut id = 0;
        let cmds = asks(&f, &mut id);
        assert_eq!(cmds.len(), 2);
        assert_eq!(cmds[0]["params"]["channels"][0], "orderbook_delta");
        assert_eq!(cmds[0]["params"]["market_ticker"], t);
        assert_eq!(cmds[1]["params"]["channels"][0], "trade");
        f.take(&json!({"id": cmds[0]["id"], "type": "subscribed", "msg": {"channel": "orderbook_delta", "sid": 2}}));
        f.take(&json!({"id": cmds[1]["id"], "type": "subscribed", "msg": {"channel": "trade", "sid": 3}}));
        (f, id)
    }

    #[test]
    fn the_book_is_a_snapshot_then_its_changes_and_a_missed_one_asks_for_a_new_snapshot() {
        let t = "FED-23DEC-T3.00";
        let (f, mut id) = book_feed(t);
        let book = |f: &Feed| f.snapshot(&[t.into()])["book"].clone();
        assert_eq!(book(&f)["live"], false);
        assert_eq!(book(&f)["said"], "book not live");
        f.take(&json!({"type": "orderbook_snapshot", "sid": 2, "seq": 2, "msg": {"market_ticker": t, "market_id": "9b0f", "clock": 4182057,
            "yes_dollars_fp": [["0.0800", "300.00"], ["0.2200", "333.00"]], "no_dollars_fp": [["0.5400", "20.00"], ["0.5600", "146.00"]]}}));
        let b = book(&f);
        assert_eq!(b["live"], true);
        assert_eq!(b["yes"][0], json!({"price": 22.0, "size": 333.0}));
        assert_eq!(b["no"][0], json!({"price": 56.0, "size": 146.0}));
        let delta = |seq: u64, p: &str, d: &str, side: &str| {
            json!({"type": "orderbook_delta", "sid": 2, "seq": seq,
            "msg": {"market_ticker": t, "market_id": "9b0f", "clock": 4182061, "price_dollars": p, "delta_fp": d, "side": side, "ts_ms": 1669149841000i64}})
        };
        f.take(&delta(3, "0.2200", "-333.00", "yes"));
        f.take(&delta(4, "0.0900", "10.00", "yes"));
        let b = book(&f);
        assert_eq!(
            b["yes"],
            json!([{"price": 9.0, "size": 10.0}, {"price": 8.0, "size": 300.0}])
        );
        f.take(&json!({"type": "orderbook_delta", "sid": 9, "seq": 5, "msg": {"market_ticker": t, "price_dollars": "0.5000", "delta_fp": "5.00", "side": "yes"}}));
        assert_eq!(
            book(&f)["live"],
            true,
            "another subscription's change is not this book's"
        );
        f.take(&delta(6, "0.1000", "1.00", "yes"));
        let b = book(&f);
        assert_eq!(
            (b["live"].clone(), b["said"].clone()),
            (json!(false), json!("book not live"))
        );
        assert_eq!(b["yes"][0]["price"], 9.0, "nothing applied after the gap");
        let cmds = asks(&f, &mut id);
        assert_eq!(
            cmds,
            vec![json!({"id": id, "cmd": "update_subscription",
            "params": {"sids": [2], "market_tickers": [t], "action": "get_snapshot"}})]
        );
        f.take(&delta(7, "0.1100", "1.00", "yes"));
        assert!(asks(&f, &mut id).is_empty(), "asked once");
        f.take(&json!({"type": "orderbook_snapshot", "sid": 2, "seq": 8, "msg": {"market_ticker": t, "yes_dollars_fp": [["0.3000", "1.00"]]}}));
        let b = book(&f);
        assert_eq!(b["live"], true);
        assert_eq!(
            (b["yes"].clone(), b["no"].clone()),
            (json!([{"price": 30.0, "size": 1.0}]), json!([]))
        );
        f.take(&delta(9, "0.3000", "2.00", "yes"));
        assert_eq!(book(&f)["yes"][0]["size"], 3.0);
    }

    #[test]
    fn a_new_market_unsubscribes_the_old_book_and_tape_and_drops_their_late_changes() {
        let (f, mut id) = book_feed("KXA-1");
        f.take(&json!({"type": "orderbook_snapshot", "sid": 2, "seq": 1, "msg": {"market_ticker": "KXA-1", "yes_dollars_fp": [["0.4000", "5.00"]]}}));
        f.want_book("KXB-1");
        let cmds = asks(&f, &mut id);
        assert_eq!(cmds[0]["cmd"], "unsubscribe");
        assert_eq!(cmds[0]["params"]["sids"], json!([2, 3]));
        assert_eq!(cmds[1]["params"]["market_ticker"], "KXB-1");
        f.take(&json!({"type": "orderbook_delta", "sid": 2, "seq": 2, "msg": {"market_ticker": "KXA-1", "price_dollars": "0.4000", "delta_fp": "1.00", "side": "yes"}}));
        assert!(f.snapshot(&["KXA-1".into()])["book"].is_null());
        let b = f.snapshot(&["KXB-1".into()])["book"].clone();
        assert_eq!(
            (b["ticker"].as_str(), b["live"].as_bool()),
            (Some("KXB-1"), Some(false))
        );
        f.take(&json!({"id": cmds[1]["id"], "type": "subscribed", "msg": {"channel": "orderbook_delta", "sid": 5}}));
        f.take(&json!({"id": cmds[2]["id"], "type": "subscribed", "msg": {"channel": "trade", "sid": 6}}));
        f.lock().want.clear();
        let cmds = asks(&f, &mut id);
        assert_eq!(
            cmds,
            vec![json!({"id": id, "cmd": "unsubscribe", "params": {"sids": [5, 6]}})],
            "unsubscribed once the page stops asking"
        );
        assert!(f.snapshot(&["KXB-1".into()])["book"].is_null());
    }

    #[test]
    fn the_tape_is_seeded_from_rest_and_kept_newest_first_without_repeats() {
        let t = "HIGHNY-22DEC23-B53.5";
        let (f, _) = book_feed(t);
        let rest = crate::chart::trades_of(
            &json!({"trades": [
            {"trade_id": "a", "ticker": t, "count_fp": "1.00", "yes_price_dollars": "0.3500", "taker_outcome_side": "yes", "created_time": "2022-11-22T20:44:00Z"},
            {"trade_id": "b", "ticker": t, "count_fp": "2.00", "yes_price_dollars": "0.3600", "taker_outcome_side": "no", "created_time": "2022-11-22T20:44:01Z"}]}),
            false,
            50,
        );
        f.seed_trades(Site::Demo, t, rest);
        let live = |id: &str, ms: i64| {
            json!({"type": "trade", "sid": 3, "seq": 2, "msg": {"trade_id": id, "market_ticker": t, "yes_price_dollars": "0.3600",
            "no_price_dollars": "0.6400", "count_fp": "136.00", "taker_side": "no", "taker_outcome_side": "no", "taker_book_side": "ask", "is_block_trade": false, "ts_ms": ms}})
        };
        f.take(&live("b", 1669149841000));
        f.take(&live("c", 1669149841000));
        f.take(&json!({"type": "trade", "msg": {"trade_id": "z", "market_ticker": "OTHER-1", "yes_price_dollars": "0.1000", "count_fp": "1.00", "ts_ms": 1}}));
        let rows = f.snapshot(&[t.into()])["trades"]["rows"].clone();
        let ids: Vec<&str> = rows
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["id"].as_str().unwrap())
            .collect();
        assert_eq!(ids, vec!["c", "b", "a"]);
        f.seed_trades(
            Site::Live,
            t,
            vec![json!({"id": "x", "ticker": t, "at_ms": 9})],
        );
        assert_eq!(
            f.snapshot(&[t.into()])["trades"]["rows"]
                .as_array()
                .unwrap()
                .len(),
            3
        );
    }

    #[test]
    fn perps_prices_book_and_trades_come_from_the_perps_socket_and_are_not_halved() {
        let f = Feed::default();
        f.lock().site = Some(Site::Demo);
        f.want_perps(&["KXBTCPERP".into()]);
        f.want_perp_book("KXBTCPERP");
        f.hear_perps_for_tests(Site::Demo, &json!({"type": "ticker", "sid": 1, "msg": {"market_ticker": "KXBTCPERP", "price": "1.2345",
            "bid": "1.2300", "ask": "1.2400", "bid_size_fp": "5.00", "ask_size_fp": "3.00", "volume_24h": "800.00",
            "volume_24h_notional_value_dollars": "987.60", "open_interest": "120.00", "open_interest_notional_value_dollars": "148.14",
            "reference_price": {"price": "1.2340", "ts_ms": 1}, "settlement_mark_price": {"price": "1.2342", "ts_ms": 1},
            "funding_rate": {"rate": 0.0001, "next_funding_time_ms": 1796100000000i64, "ts_ms": 1}, "ts_ms": 1}}));
        let s = f.perp_snapshot(&["KXBTCPERP".into()]);
        let q = &s["quotes"]["KXBTCPERP"];
        assert_eq!(
            (
                q["price"].as_f64(),
                q["open_interest"].as_f64(),
                q["volume_24h"].as_f64()
            ),
            (Some(1.2345), Some(120.0), Some(800.0))
        );
        assert_eq!(
            (q["reference_price"].as_f64(), q["funding"]["rate"].as_f64()),
            (Some(1.234), Some(0.0001))
        );
        assert_eq!(q["fresh"], true);
        let mut id = 0;
        let wanted = f.perp_book_wanted();
        let cmds = f.lock().perp.lane.commands(wanted, &mut id);
        f.hear_perps_for_tests(Site::Demo, &json!({"id": cmds[0]["id"], "type": "subscribed", "msg": {"channel": "orderbook_delta", "sid": 4}}));
        f.hear_perps_for_tests(Site::Demo, &json!({"type": "orderbook_snapshot", "sid": 4, "seq": 1, "msg": {"market_ticker": "KXBTCPERP",
            "bid": [["1.2300", "5.00"], ["1.2200", "1.00"]], "ask": [["1.2400", "3.00"], ["1.2500", "9.00"]]}}));
        f.hear_perps_for_tests(Site::Demo, &json!({"type": "orderbook_delta", "sid": 4, "seq": 2, "msg": {"market_ticker": "KXBTCPERP",
            "price": "1.2400", "delta": "-3.00", "side": "ask", "ts_ms": 2}}));
        let b = &f.perp_snapshot(&["KXBTCPERP".into()])["book"];
        assert_eq!(b["live"], true);
        assert_eq!(b["bids"][0], json!({"price": 1.23, "size": 5.0}));
        assert_eq!(b["asks"], json!([{"price": 1.25, "size": 9.0}]));
        f.hear_perps_for_tests(Site::Demo, &json!({"type": "trade", "sid": 5, "seq": 1, "msg": {"trade_id": "p1", "market_ticker": "KXBTCPERP",
            "price": "1.2345", "count": "2.00", "taker_side": "bid", "is_block_trade": false, "ts_ms": 7}}));
        assert_eq!(
            f.perp_snapshot(&["KXBTCPERP".into()])["trades"]["rows"][0]["size"],
            2.0
        );
        assert!(
            f.snapshot(&["KXBTCPERP".into()])["book"].is_null(),
            "the predictions lane is apart"
        );
    }

    #[allow(clippy::result_large_err)]
    #[test]
    fn a_refused_perps_socket_is_said_in_kalshis_words_and_never_marks_the_key() {
        let _one = crate::REFUSED_TESTS
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let d = tempfile::tempdir().unwrap();
        let st = store::Store::open(&d.path().join("s.db")).unwrap();
        crate::mark_refusals(d.path(), &st);
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("ws://{}/trade-api/ws/v2/margin", l.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (tcp, _) = l.accept().unwrap();
            let _ = tungstenite::accept_hdr(
                tcp,
                |_: &tungstenite::handshake::server::Request,
                 _: tungstenite::handshake::server::Response| {
                    Err(tungstenite::http::Response::builder()
                        .status(403)
                        .body(None)
                        .unwrap())
                },
            );
        });
        let f = Feed::default();
        f.lock().site = Some(Site::Demo);
        let r = f.perp_session(Site::Demo, &url, vec![], QUIET, &|| true);
        server.join().unwrap();
        assert_eq!(
            r.err().as_deref(),
            Some("Kalshi refused the perps websocket (HTTP 403)")
        );
        assert!(crate::mark_refusals(d.path(), &st).is_none());
        assert!(perp_ws_at(d.path(), Site::Live).starts_with("ws://127.0.0.1:9/"));
    }

    #[test]
    fn the_feed_is_not_opened_without_a_viewer_or_a_stop() {
        let f = Feed::default();
        assert!(!f.needed(false));
        assert!(f.needed(true));
        f.viewed();
        assert!(f.needed(false));
    }
}
