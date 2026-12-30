//! The quote socket: live quotes for the symbols the screen is showing, nothing more.
//! It opens only while some symbol is wanted and closes when none is.

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::io::ErrorKind;
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tungstenite::Message;
use tungstenite::client::IntoClientRequest as _;

use crate::shapes::num;
use crate::sign::{Keys, ws_frame};
use crate::us_symbol;

/// A symbol nobody asked for this long is unsubscribed (a builder default).
pub const WANTED_FOR: Duration = Duration::from_secs(60);
/// The signed refresh: Moomoo closes a socket not refreshed within 10 minutes and suggests 5.
pub const REFRESH_EVERY: Duration = Duration::from_secs(300);
/// A refresh or the auth not answered within this long: the socket is opened again (a builder default).
const ANSWER_WAIT: Duration = Duration::from_secs(30);
/// Subscription slots when the account's own number is not read yet (the account's: 100).
pub const SLOTS_DEFAULT: usize = 100;
const CONNECT_FOR: Duration = Duration::from_secs(10);
const WAKE: Duration = Duration::from_millis(100);
const TICK: Duration = Duration::from_millis(500);
const BACKOFF_MOST: Duration = Duration::from_secs(120);
const QUOTES_KEPT: usize = 400;

#[derive(Clone, Debug, Default, PartialEq)]
struct Live {
    last: Option<f64>,
    open: Option<f64>,
    high: Option<f64>,
    low: Option<f64>,
    prev_close: Option<f64>,
    volume: Option<f64>,
    data_time_ms: Option<i64>,
    pre: Option<f64>,
    after: Option<f64>,
    overnight: Option<f64>,
    heard: Option<Instant>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct QuotePush {
    pub symbol: String,
    pub last: Option<f64>,
    pub open: Option<f64>,
    pub high: Option<f64>,
    pub low: Option<f64>,
    pub prev_close: Option<f64>,
    pub volume: Option<f64>,
    pub data_time_ms: Option<i64>,
    pub pre: Option<f64>,
    pub after: Option<f64>,
    pub overnight: Option<f64>,
}

type QuoteHook = Arc<dyn Fn(QuotePush) + Send + Sync>;

#[derive(Default)]
struct State {
    want: HashMap<String, Instant>,
    quotes: HashMap<String, Live>,
    connected: bool,
    said: Option<String>,
    limit: usize,
    subscribed: BTreeSet<String>,
    full: BTreeSet<String>,
    refused: BTreeSet<String>,
    quota_said: Option<String>,
    order: VecDeque<String>,
    on_quote: Option<QuoteHook>,
}

#[derive(Clone, Default)]
pub struct Feed {
    state: Arc<Mutex<State>>,
    running: Arc<AtomicBool>,
}

fn merge(old: Option<f64>, v: &Value) -> Option<f64> {
    num(v).or(old)
}

impl Feed {
    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Marks tickers as shown now; each stays subscribed while asked for again within a minute.
    pub fn want(&self, tickers: &[String]) {
        let now = Instant::now();
        let mut s = self.lock();
        for t in tickers {
            if us_symbol(t).is_some() {
                s.want.insert(t.to_ascii_uppercase(), now);
            }
        }
    }

    /// The account's own subscription slots, from its permissions.
    pub fn set_limit(&self, n: usize) {
        self.lock().limit = n;
    }

    fn limit(s: &State) -> usize {
        if s.limit == 0 { SLOTS_DEFAULT } else { s.limit }
    }

    fn wanted(&self) -> BTreeSet<String> {
        let mut s = self.lock();
        s.want.retain(|_, at| at.elapsed() < WANTED_FOR);
        s.want.keys().cloned().collect()
    }

    fn needed(&self) -> bool {
        !self.wanted().is_empty()
    }

    pub fn running(&self) -> bool {
        self.running.load(Ordering::SeqCst)
    }

    pub fn set_on_quote(&self, cb: Arc<dyn Fn(QuotePush) + Send + Sync>) {
        self.lock().on_quote = Some(cb);
    }

    /// The live quotes of these tickers, with the socket's state and its slots.
    pub fn snapshot(&self, tickers: &[String]) -> Value {
        let s = self.lock();
        let mut quotes = serde_json::Map::new();
        for t in tickers {
            let t = t.to_ascii_uppercase();
            let Some(q) = s.quotes.get(&t) else { continue };
            let change = match (q.last, q.prev_close) {
                (Some(l), Some(c)) if c > 0.0 => {
                    json!({"change": l - c, "change_pct": (l - c) / c * 100.0})
                }
                _ => json!({"change": null, "change_pct": null}),
            };
            quotes.insert(
                t.clone(),
                json!({
                    "last": q.last, "open": q.open, "high": q.high, "low": q.low,
                    "prev_close": q.prev_close, "volume": q.volume,
                    "change": change["change"], "change_pct": change["change_pct"],
                    "data_time_ms": q.data_time_ms,
                    "pre": q.pre, "after": q.after, "overnight": q.overnight,
                    "heard_s": q.heard.map(|h| h.elapsed().as_secs()),
                }),
            );
        }
        let limit = Self::limit(&s);
        let full: Vec<&String> = tickers
            .iter()
            .filter(|t| s.full.contains(&t.to_ascii_uppercase()))
            .collect();
        let refused: Vec<&String> = tickers
            .iter()
            .filter(|t| s.refused.contains(&t.to_ascii_uppercase()))
            .collect();
        json!({
            "connected": s.connected,
            "said": s.said,
            "slots": {"used": s.subscribed.len(), "limit": limit},
            "full": full,
            "full_words": if full.is_empty() { Value::Null } else {
                json!(format!(
                    "Moomoo's {limit} subscription slots are in use{}: {} not subscribed",
                    s.quota_said.as_deref().map(|w| format!(" ({w})")).unwrap_or_default(),
                    full.iter().map(|t| t.as_str()).collect::<Vec<_>>().join(", ")
                ))
            },
            "refused": refused,
            "quotes": quotes,
        })
    }

    /// Starts the socket if some symbol is wanted and it is not running.
    pub fn ensure(&self, keys: Arc<Keys>) {
        if !self.needed() || self.running.swap(true, Ordering::SeqCst) {
            return;
        }
        let me = self.clone();
        let spawned = std::thread::Builder::new()
            .name("moomoo-feed".into())
            .spawn(move || {
                let mut wait = Duration::from_secs(2);
                while me.needed() {
                    let t0 = Instant::now();
                    let r = me.session(crate::ws_url(), &keys, REFRESH_EVERY, &|| me.needed());
                    me.lock().connected = false;
                    if let Err(e) = r {
                        me.lock().said = Some(keys.scrub(&e));
                    }
                    if t0.elapsed() > Duration::from_secs(60) {
                        wait = Duration::from_secs(2);
                    }
                    let until = Instant::now() + wait;
                    while Instant::now() < until && me.needed() {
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
        url: &str,
        keys: &Keys,
        refresh_every: Duration,
        keep: &dyn Fn() -> bool,
    ) -> Result<(), String> {
        let mut ws = connect(url)?;
        send(&mut ws, &ws_frame(keys, "auth", now_ms()))?;
        let asked = Instant::now();
        loop {
            if asked.elapsed() > ANSWER_WAIT {
                return Err("Moomoo's quote socket did not answer its sign-in".into());
            }
            match read_one(&mut ws)? {
                Some(v) if v.get("session_id").is_some() => break,
                Some(v) if v.get("code").and_then(Value::as_i64).is_some() => {
                    return Err(format!(
                        "Moomoo refused the quote socket's sign-in ({})",
                        v["code"].as_i64().unwrap_or_default()
                    ));
                }
                _ => {}
            }
        }
        {
            let mut s = self.lock();
            s.connected = true;
            s.said = None;
            s.subscribed.clear();
            s.full.clear();
            s.refused.clear();
            s.quota_said = None;
        }
        let mut refreshed = Instant::now();
        let mut awaiting: Option<Instant> = None;
        let mut pending: VecDeque<(String, Vec<String>)> = VecDeque::new();
        let mut n = 0u64;
        while keep() {
            let want = self.wanted();
            let (new, gone) = {
                let mut s = self.lock();
                let limit = Self::limit(&s);
                s.full.retain(|t| want.contains(t));
                s.refused.retain(|t| want.contains(t));
                let gone: Vec<String> = s
                    .subscribed
                    .iter()
                    .filter(|t| !want.contains(*t))
                    .cloned()
                    .collect();
                for t in &gone {
                    s.subscribed.remove(t);
                }
                let mut new = vec![];
                for t in &want {
                    if s.subscribed.contains(t) || s.refused.contains(t) {
                        continue;
                    }
                    if s.subscribed.len() + new.len() >= limit || s.quota_said.is_some() {
                        s.full.insert(t.clone());
                        continue;
                    }
                    s.full.remove(t);
                    new.push(t.clone());
                }
                for t in &new {
                    s.subscribed.insert(t.clone());
                }
                (new, gone)
            };
            if !gone.is_empty() {
                n += 1;
                let codes: Vec<String> = gone.iter().filter_map(|t| us_symbol(t)).collect();
                send(
                    &mut ws,
                    &json!({"id": format!("unsub-{n}"), "action": "unsubscribe", "quote": codes}),
                )?;
            }
            if !new.is_empty() {
                n += 1;
                let id = format!("sub-{n}");
                let codes: Vec<String> = new.iter().filter_map(|t| us_symbol(t)).collect();
                send(
                    &mut ws,
                    &json!({"id": id, "action": "subscribe", "quote": codes}),
                )?;
                pending.push_back((id, new));
            }
            if refreshed.elapsed() >= refresh_every && awaiting.is_none() {
                send(&mut ws, &ws_frame(keys, "refresh", now_ms()))?;
                awaiting = Some(Instant::now());
                refreshed = Instant::now();
            }
            if awaiting.is_some_and(|a| a.elapsed() > ANSWER_WAIT) {
                return Err(
                    "Moomoo's quote socket did not answer its refresh; it is opened again".into(),
                );
            }
            let Some(v) = read_one(&mut ws)? else {
                continue;
            };
            if v.get("session_id").is_some() {
                awaiting = None;
            } else if v.get("type").and_then(Value::as_str) == Some("QUOTE") {
                self.heard_quote(&v);
            } else if v.get("ret_code").is_some() {
                self.heard_ack(&v, &mut pending);
            } else if let Some(c) = v.get("code").and_then(Value::as_i64) {
                return Err(format!(
                    "Moomoo's quote socket said {c}; it is opened again"
                ));
            }
        }
        let _ = ws.close(None);
        let _ = ws.flush();
        Ok(())
    }

    fn heard_ack(&self, v: &Value, pending: &mut VecDeque<(String, Vec<String>)>) {
        let id = v["data"]["id"].as_str().map(str::to_string);
        let at = match &id {
            Some(id) => pending
                .iter()
                .enumerate()
                .find(|(_, (p, _))| p == id)
                .map(|(i, _)| i),
            None => (!pending.is_empty()).then_some(0),
        };
        let Some(batch) = at.and_then(|i| pending.remove(i)).map(|(_, b)| b) else {
            return;
        };
        let code = v["ret_code"].as_i64().unwrap_or(0);
        let mut s = self.lock();
        if code == -12 {
            s.quota_said = Some("Moomoo said its subscription quota is full".into());
            for t in batch {
                s.subscribed.remove(&t);
                s.full.insert(t);
            }
        } else if code != 0 {
            for t in batch {
                s.subscribed.remove(&t);
                s.refused.insert(t);
            }
        } else {
            for sk in v["skipped"].as_array().into_iter().flatten() {
                if let Some(c) = sk["code"].as_str() {
                    let t = crate::shapes::ticker_of(c);
                    s.subscribed.remove(&t);
                    s.refused.insert(t);
                }
            }
        }
    }

    fn heard_quote(&self, v: &Value) {
        let Some(t) = v["symbol"].as_str().and_then(|c| c.strip_prefix("US.")) else {
            return;
        };
        let d = &v["data"];
        let (push, hook) = {
            let mut s = self.lock();
            if !s.quotes.contains_key(t) {
                s.order.push_back(t.to_string());
                while s.order.len() > QUOTES_KEPT {
                    if let Some(old) = s.order.pop_front() {
                        s.quotes.remove(&old);
                    }
                }
            }
            let push = {
                let q = s.quotes.entry(t.to_string()).or_default();
                q.last = merge(q.last, &d["last_price"]);
                q.open = merge(q.open, &d["open_price"]);
                q.high = merge(q.high, &d["high_price"]);
                q.low = merge(q.low, &d["low_price"]);
                q.prev_close = merge(q.prev_close, &d["prev_close_price"]);
                q.volume = merge(q.volume, &d["volume"]);
                q.data_time_ms = d["data_time_ms"].as_i64().or(q.data_time_ms);
                q.pre = merge(q.pre, &d["pre_market"]["price"]);
                q.after = merge(q.after, &d["after_market"]["price"]);
                q.overnight = merge(q.overnight, &d["overnight"]["price"]);
                q.heard = Some(Instant::now());
                QuotePush {
                    symbol: t.to_string(),
                    last: q.last,
                    open: q.open,
                    high: q.high,
                    low: q.low,
                    prev_close: q.prev_close,
                    volume: q.volume,
                    data_time_ms: q.data_time_ms,
                    pre: q.pre,
                    after: q.after,
                    overnight: q.overnight,
                }
            };
            (push, s.on_quote.clone())
        };
        if let Some(cb) = hook {
            cb(push);
        }
    }

    #[cfg(any(test, feature = "fake"))]
    pub fn hear_for_tests(&self, v: &Value) {
        self.lock().connected = true;
        self.heard_quote(v);
    }
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

type Socket = tungstenite::WebSocket<tungstenite::stream::MaybeTlsStream<TcpStream>>;

fn send(ws: &mut Socket, v: &Value) -> Result<(), String> {
    ws.send(Message::Text(v.to_string()))
        .map_err(|_| "Moomoo's quote socket closed".to_string())
}

fn connect(url: &str) -> Result<Socket, String> {
    let req = url
        .into_client_request()
        .map_err(|_| "the quote socket's address is not right".to_string())?;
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
        .ok_or("Moomoo's quote socket address could not be found")?;
    let tcp = TcpStream::connect_timeout(&addr, CONNECT_FOR)
        .map_err(|e| format!("Moomoo's quote socket did not answer ({:?})", e.kind()))?;
    let _ = tcp.set_read_timeout(Some(CONNECT_FOR));
    let _ = tcp.set_write_timeout(Some(CONNECT_FOR));
    let probe = tcp
        .try_clone()
        .map_err(|_| "the quote socket could not be set up".to_string())?;
    let (ws, _) = tungstenite::client_tls(req, tcp).map_err(|e| match e {
        tungstenite::HandshakeError::Failure(tungstenite::Error::Http(r)) => {
            format!(
                "Moomoo refused the quote socket (HTTP {})",
                r.status().as_u16()
            )
        }
        _ => "the quote socket's handshake did not finish".to_string(),
    })?;
    let _ = probe.set_read_timeout(Some(WAKE));
    Ok(ws)
}

/// One read: a message, or nothing within the wake. Protocol pings are answered by the library.
/// A quiet socket is not closed: Moomoo is silent while nothing trades.
fn read_one(ws: &mut Socket) -> Result<Option<Value>, String> {
    match ws.read() {
        Ok(Message::Text(t)) => Ok(serde_json::from_str::<Value>(&t).ok()),
        Ok(Message::Close(_)) => Err("Moomoo closed the quote socket".into()),
        Ok(_) => Ok(None),
        Err(tungstenite::Error::Io(e))
            if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) =>
        {
            let _ = ws.flush();
            Ok(None)
        }
        Err(_) => Err("the quote socket closed".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    fn serve(
        script: impl FnOnce(&mut tungstenite::WebSocket<TcpStream>) -> Vec<Value> + Send + 'static,
    ) -> (String, std::thread::JoinHandle<Vec<Value>>) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("ws://{}/ws", l.local_addr().unwrap());
        let h = std::thread::spawn(move || {
            let (tcp, _) = l.accept().unwrap();
            let mut ws = tungstenite::accept(tcp).unwrap();
            script(&mut ws)
        });
        (url, h)
    }

    fn read_json(ws: &mut tungstenite::WebSocket<TcpStream>) -> Value {
        loop {
            if let Message::Text(t) = ws.read().unwrap() {
                return serde_json::from_str(&t).unwrap();
            }
        }
    }

    #[test]
    fn a_session_signs_in_first_subscribes_what_is_wanted_hears_quotes_and_refreshes() {
        let (url, server) = serve(|ws| {
            let mut seen = vec![read_json(ws)];
            ws.send(Message::Text(
                json!({"id": "auth", "session_id": "1", "server_time": 1}).to_string(),
            ))
            .unwrap();
            let sub = read_json(ws);
            let id = sub["id"].clone();
            seen.push(sub);
            ws.send(Message::Text(json!({"ret_code": 0, "ret_msg": "success", "data": {"id": id, "code": 0, "message": ""}}).to_string())).unwrap();
            ws.send(Message::Text(json!({"timestamp": 1, "type": "QUOTE", "symbol": "US.AAPL", "data": {"data_time_ms": 1710000000000i64, "last_price": 180.12, "prev_close_price": 179.66, "pre_market": {"price": 181.0}}}).to_string())).unwrap();
            seen.push(read_json(ws));
            ws.send(Message::Text(
                json!({"id": "refresh", "session_id": "1", "server_time": 2}).to_string(),
            ))
            .unwrap();
            std::thread::sleep(Duration::from_millis(300));
            ws.close(None).ok();
            let _ = ws.flush();
            seen
        });
        let f = Feed::default();
        f.want(&["AAPL".into()]);
        let k = crate::sign::test_keys();
        let deadline = Instant::now() + Duration::from_secs(10);
        let r = f.session(&url, &k, Duration::from_millis(200), &|| {
            Instant::now() < deadline
        });
        assert!(r.is_err(), "the stand-in closed it");
        let seen = server.join().unwrap();
        assert_eq!(seen[0]["action"], "auth");
        assert_eq!(seen[0]["data"]["auth_type"], "appkey");
        assert_eq!(seen[1]["action"], "subscribe");
        assert_eq!(seen[1]["quote"], json!(["US.AAPL"]));
        assert!(seen[1].get("order_book").is_none() && seen[1].get("ticker").is_none());
        assert_eq!(seen[2]["action"], "refresh");
        assert!(seen[2]["data"].get("auth_type").is_none());
        let s = f.snapshot(&["AAPL".into()]);
        assert_eq!(s["quotes"]["AAPL"]["last"], 180.12);
        assert_eq!(s["quotes"]["AAPL"]["pre"], 181.0);
        assert!((s["quotes"]["AAPL"]["change"].as_f64().unwrap() - 0.46).abs() < 1e-9);
    }

    #[test]
    fn past_the_slots_a_symbol_is_said_full_and_never_asked() {
        let (url, server) = serve(|ws| {
            let mut seen = vec![read_json(ws)];
            ws.send(Message::Text(json!({"session_id": "1"}).to_string()))
                .unwrap();
            seen.push(read_json(ws));
            std::thread::sleep(Duration::from_millis(300));
            ws.close(None).ok();
            let _ = ws.flush();
            seen
        });
        let f = Feed::default();
        f.set_limit(1);
        f.want(&["AAPL".into(), "MSFT".into()]);
        let k = crate::sign::test_keys();
        let deadline = Instant::now() + Duration::from_secs(10);
        let _ = f.session(&url, &k, REFRESH_EVERY, &|| Instant::now() < deadline);
        let seen = server.join().unwrap();
        assert_eq!(seen[1]["quote"], json!(["US.AAPL"]));
        let s = f.snapshot(&["AAPL".into(), "MSFT".into()]);
        assert_eq!(s["full"], json!(["MSFT"]));
        assert!(
            s["full_words"]
                .as_str()
                .unwrap()
                .contains("1 subscription slots are in use: MSFT not subscribed"),
            "{s}"
        );
    }

    #[test]
    fn a_quota_refusal_moves_its_batch_to_full_and_a_refused_sign_in_is_said() {
        let f = Feed::default();
        let mut pending = VecDeque::from([("sub-1".to_string(), vec!["AAPL".to_string()])]);
        f.lock().subscribed.insert("AAPL".into());
        f.heard_ack(&json!({"ret_code": -12, "ret_msg": "subscription quota exceeded", "error": {"code": "sub_quota_exceeded"}}), &mut pending);
        let s = f.snapshot(&["AAPL".into()]);
        assert_eq!(s["full"], json!(["AAPL"]));
        assert!(
            s["full_words"]
                .as_str()
                .unwrap()
                .contains("Moomoo said its subscription quota is full")
        );
        let (url, server) = serve(|ws| {
            let seen = vec![read_json(ws)];
            ws.send(Message::Text(
                json!({"id": "auth", "code": 4002, "msg": "auth_failed"}).to_string(),
            ))
            .unwrap();
            std::thread::sleep(Duration::from_millis(200));
            seen
        });
        let g = Feed::default();
        g.want(&["AAPL".into()]);
        let e = g
            .session(&url, &crate::sign::test_keys(), REFRESH_EVERY, &|| true)
            .unwrap_err();
        assert!(e.contains("4002"), "{e}");
        server.join().unwrap();
    }

    #[test]
    fn a_symbol_no_longer_asked_for_lapses() {
        let f = Feed::default();
        f.want(&["AAPL".into(), "../x".into()]);
        assert_eq!(f.wanted().len(), 1);
        f.lock().want.insert(
            "AAPL".into(),
            Instant::now() - WANTED_FOR - Duration::from_secs(1),
        );
        assert!(!f.needed());
    }

    #[test]
    fn quote_hook_receives_live_pushes_including_session_prices() {
        let f = Feed::default();
        let got = Arc::new(Mutex::new(Vec::new()));
        let got2 = Arc::clone(&got);
        f.set_on_quote(Arc::new(move |p| {
            got2.lock().unwrap().push(p);
        }));
        f.hear_for_tests(&json!({
            "symbol": "US.NVDA",
            "data": {
                "last_price": 135.0,
                "prev_close_price": 134.0,
                "data_time_ms": 1766066400000i64,
                "pre_market": {"price": 136.25},
                "after_market": {"price": 135.5},
                "overnight": {"price": 136.0}
            }
        }));
        let pushes = got.lock().unwrap();
        assert_eq!(pushes.len(), 1);
        assert_eq!(pushes[0].symbol, "NVDA");
        assert_eq!(pushes[0].last, Some(135.0));
        assert_eq!(pushes[0].pre, Some(136.25));
        assert_eq!(pushes[0].after, Some(135.5));
        assert_eq!(pushes[0].overnight, Some(136.0));
        assert_eq!(pushes[0].data_time_ms, Some(1766066400000i64));
    }
}
