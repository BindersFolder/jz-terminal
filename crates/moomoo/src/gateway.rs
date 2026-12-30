//! Moomoo's gateway program (OpenD): the live price levels of the symbols on the screen, pushed
//! as they change. It reads market data only: `ASKS` is every request it can make.

use std::collections::{BTreeSet, HashMap};
use std::io::{ErrorKind, Read as _, Write as _};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use sha1::{Digest as _, Sha1};

use crate::us_symbol;

const HELLO: u32 = 1001;
const STATE: u32 = 1002;
const ALIVE: u32 = 1004;
const SUBSCRIBE: u32 = 3001;
const SLOTS: u32 = 3003;
const PUSHED_BOOK: u32 = 3013;
/// Every request this client can send.
pub const ASKS: [u32; 5] = [HELLO, STATE, ALIVE, SUBSCRIBE, SLOTS];

/// The socket's name in the user's runtime folder.
pub const SOCKET: &str = "jz-moomoo-l2.sock";
/// A symbol nobody asked for this long is let go; Moomoo wants a subscription held a full minute.
pub const WANTED_FOR: Duration = Duration::from_secs(65);
/// A refused symbol is asked again after this long (a builder default).
const REFUSED_FOR: Duration = Duration::from_secs(60);
/// Moomoo asks for a sign of life every 10 s; sooner, so a sleeping Mac is noticed soon.
const ALIVE_EVERY: Duration = Duration::from_secs(4);
/// Nothing heard for this long: the link is dead and is opened again (a builder default).
const SILENT_FOR: Duration = Duration::from_secs(12);
const WAKE: Duration = Duration::from_millis(100);
const WAIT_FIRST: Duration = Duration::from_secs(2);
const WAIT_MOST: Duration = Duration::from_secs(10);
const HEAD: usize = 44;
const BODY_MOST: usize = 4_000_000;
const US: i64 = 11;
const PRICE_LEVELS: i64 = 2;

pub const NOT_REACHED: &str = "Moomoo's gateway is not reached: the Mac has to be awake, with the gateway (OpenD) running and signed in";
pub const NOT_SIGNED_IN: &str = "Moomoo's gateway is running but not signed in";

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Level {
    pub price: f64,
    pub size: f64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Book {
    /// Best first.
    pub bids: Vec<Level>,
    /// Best first.
    pub asks: Vec<Level>,
    /// When Moomoo last had either side from the exchange.
    pub time_ms: Option<i64>,
}

/// What the screen may show of one symbol now. A book is here only while the link is good.
#[derive(Clone, Debug, Default)]
pub struct Look {
    pub connected: bool,
    pub said: Option<String>,
    /// Goes up with each change of the book.
    pub turn: u64,
    pub book: Option<Arc<Book>>,
}

#[derive(Default)]
struct State {
    want: HashMap<String, Instant>,
    books: HashMap<String, (u64, Arc<Book>)>,
    subscribed: BTreeSet<String>,
    refused: HashMap<String, (Instant, String)>,
    connected: bool,
    said: Option<String>,
    slots: Option<(i64, i64)>,
    turn: u64,
    place: Option<PathBuf>,
}

#[derive(Clone, Default)]
pub struct Gateway {
    state: Arc<Mutex<State>>,
    running: Arc<AtomicBool>,
}

#[cfg(not(any(test, feature = "fake")))]
fn default_place() -> Option<PathBuf> {
    std::env::var_os("XDG_RUNTIME_DIR").map(|d| Path::new(&d).join(SOCKET))
}

#[cfg(any(test, feature = "fake"))]
fn default_place() -> Option<PathBuf> {
    None
}

/// Moomoo writes whole numbers as text in places.
fn number(v: &Value) -> Option<f64> {
    v.as_f64()
        .or_else(|| v.as_str()?.trim().parse().ok())
        .filter(|x| x.is_finite())
}

fn levels(v: &Value, best_is_high: bool) -> Vec<Level> {
    let mut out: Vec<Level> = v
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|l| {
            let price = number(&l["price"]).filter(|p| *p > 0.0)?;
            let size = number(&l["volume"]).filter(|s| *s > 0.0)?;
            Some(Level { price, size })
        })
        .collect();
    out.sort_by(|a, b| {
        let up = a.price.total_cmp(&b.price);
        if best_is_high { up.reverse() } else { up }
    });
    out
}

/// One pushed book and its ticker; every push is the whole book.
pub fn book_of(v: &Value) -> Option<(String, Book)> {
    let s = &v["s2c"];
    if s["security"]["market"].as_i64() != Some(US) {
        return None;
    }
    let ticker = s["security"]["code"].as_str()?.to_ascii_uppercase();
    let time_ms = ["svrRecvTimeBidTimestamp", "svrRecvTimeAskTimestamp"]
        .iter()
        .filter_map(|k| number(&s[*k]).filter(|t| *t > 0.0))
        .map(|t| (t * 1000.0).round() as i64)
        .max();
    Some((
        ticker,
        Book {
            bids: levels(&s["orderBookBidList"], true),
            asks: levels(&s["orderBookAskList"], false),
            time_ms,
        },
    ))
}

fn frame(id: u32, serial: u32, body: &[u8]) -> Vec<u8> {
    let mut f = Vec::with_capacity(HEAD + body.len());
    f.extend_from_slice(b"FT");
    f.extend_from_slice(&id.to_le_bytes());
    f.extend_from_slice(&[1, 0]);
    f.extend_from_slice(&serial.to_le_bytes());
    f.extend_from_slice(&(body.len() as u32).to_le_bytes());
    f.extend_from_slice(&Sha1::digest(body));
    f.extend_from_slice(&[0; 8]);
    f.extend_from_slice(body);
    f
}

struct Said {
    id: u32,
    serial: u32,
    body: Value,
}

struct Wire {
    link: UnixStream,
    held: Vec<u8>,
    serial: u32,
}

impl Wire {
    fn open(place: &Path) -> Result<Wire, String> {
        let link = UnixStream::connect(place).map_err(|_| NOT_REACHED.to_string())?;
        link.set_read_timeout(Some(WAKE))
            .and_then(|()| link.set_write_timeout(Some(ALIVE_EVERY)))
            .map_err(|_| NOT_REACHED.to_string())?;
        Ok(Wire {
            link,
            held: vec![],
            serial: 0,
        })
    }

    fn ask(&mut self, id: u32, c2s: Value) -> Result<u32, String> {
        assert!(ASKS.contains(&id), "{id} is not a request this client has");
        self.serial += 1;
        let body = json!({ "c2s": c2s }).to_string();
        self.link
            .write_all(&frame(id, self.serial, body.as_bytes()))
            .map_err(|_| NOT_REACHED.to_string())?;
        Ok(self.serial)
    }

    fn cut(&mut self) -> Result<Option<Said>, String> {
        if self.held.len() < HEAD {
            return Ok(None);
        }
        let four = |at: usize| {
            u32::from_le_bytes([
                self.held[at],
                self.held[at + 1],
                self.held[at + 2],
                self.held[at + 3],
            ])
        };
        let len = four(12) as usize;
        if &self.held[..2] != b"FT" || self.held[6] != 1 || len > BODY_MOST {
            return Err("Moomoo's gateway sent something this program cannot read".into());
        }
        if self.held.len() < HEAD + len {
            return Ok(None);
        }
        let (id, serial) = (four(2), four(8));
        let body = serde_json::from_slice(&self.held[HEAD..HEAD + len])
            .map_err(|_| "Moomoo's gateway sent something this program cannot read".to_string())?;
        self.held.drain(..HEAD + len);
        Ok(Some(Said { id, serial, body }))
    }

    /// The next message, or none when nothing came for a moment.
    fn next(&mut self) -> Result<Option<Said>, String> {
        if let Some(s) = self.cut()? {
            return Ok(Some(s));
        }
        let mut b = [0u8; 65_536];
        match self.link.read(&mut b) {
            Ok(0) => Err(NOT_REACHED.into()),
            Ok(n) => {
                self.held.extend_from_slice(&b[..n]);
                self.cut()
            }
            Err(e)
                if matches!(
                    e.kind(),
                    ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted
                ) =>
            {
                Ok(None)
            }
            Err(_) => Err(NOT_REACHED.into()),
        }
    }
}

fn good(v: &Value) -> bool {
    v["retType"].as_i64() == Some(0)
}

fn words(v: &Value) -> String {
    let w: String = v["retMsg"]
        .as_str()
        .unwrap_or("no reason given")
        .chars()
        .take(160)
        .collect();
    format!("Moomoo's gateway said: {w}")
}

fn subscribe(ticker: &str, on: bool) -> Value {
    json!({
        "securityList": [{"market": US, "code": ticker}],
        "subTypeList": [PRICE_LEVELS],
        "isSubOrUnSub": on,
        "isRegOrUnRegPush": on,
        "isFirstPush": true,
    })
}

impl Gateway {
    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// The gateway's socket, in place of the runtime folder's.
    pub fn use_place(&self, p: PathBuf) {
        self.lock().place = Some(p);
    }

    /// Marks a ticker as shown now, and opens the link when it is closed.
    pub fn want(&self, ticker: &str) {
        if us_symbol(ticker).is_none() {
            return;
        }
        self.lock()
            .want
            .insert(ticker.trim().to_ascii_uppercase(), Instant::now());
        self.ensure();
    }

    pub fn look(&self, ticker: &str) -> Look {
        let t = ticker.trim().to_ascii_uppercase();
        let s = self.lock();
        let held = s.books.get(&t).filter(|_| s.connected);
        Look {
            connected: s.connected,
            said: s
                .refused
                .get(&t)
                .map(|(_, w)| w.clone())
                .or_else(|| s.said.clone()),
            turn: held.map_or(0, |(n, _)| *n),
            book: held.map(|(_, b)| b.clone()),
        }
    }

    /// For Setup: the link and Moomoo's count of its slots.
    pub fn status(&self) -> Value {
        let s = self.lock();
        json!({
            "connected": s.connected,
            "said": s.said,
            "in_use": self.running.load(Ordering::SeqCst),
            "slots": s.slots.map(|(used, left)| json!({"used": used, "left": left})),
        })
    }

    fn wanted(&self) -> BTreeSet<String> {
        let mut s = self.lock();
        s.want.retain(|_, at| at.elapsed() < WANTED_FOR);
        s.want.keys().cloned().collect()
    }

    fn close(&self, said: Option<String>) {
        let mut s = self.lock();
        s.connected = false;
        s.said = said;
        s.books.clear();
        s.subscribed.clear();
        s.refused.clear();
        s.slots = None;
    }

    fn ensure(&self) {
        if self.running.swap(true, Ordering::SeqCst) {
            return;
        }
        let me = self.clone();
        let spawned = std::thread::Builder::new()
            .name("moomoo-gateway".into())
            .spawn(move || {
                let mut wait = WAIT_FIRST;
                while !me.wanted().is_empty() {
                    let t0 = Instant::now();
                    let place = me.lock().place.clone().or_else(default_place);
                    let r = match place {
                        Some(p) => me.session(&p),
                        None => Err(NOT_REACHED.into()),
                    };
                    me.close(r.err());
                    if t0.elapsed() > SILENT_FOR {
                        wait = WAIT_FIRST;
                    }
                    let until = Instant::now() + wait;
                    while Instant::now() < until && !me.wanted().is_empty() {
                        std::thread::sleep(WAKE);
                    }
                    wait = (wait * 2).min(WAIT_MOST);
                }
                me.running.store(false, Ordering::SeqCst);
            });
        if spawned.is_err() {
            self.running.store(false, Ordering::SeqCst);
        }
    }

    fn session(&self, place: &Path) -> Result<(), String> {
        let mut w = Wire::open(place)?;
        w.ask(
            HELLO,
            json!({
                "clientVer": 300, "clientID": "jz-terminal", "recvNotify": false,
                "packetEncAlgo": -1, "pushProtoFmt": 1, "programmingLanguage": "Rust",
            }),
        )?;
        let mut heard = Instant::now();
        let mut asked = Instant::now();
        let mut pending: HashMap<u32, String> = HashMap::new();
        let mut hello = false;
        loop {
            if heard.elapsed() > SILENT_FOR {
                return Err(NOT_REACHED.into());
            }
            if hello {
                let want = self.wanted();
                if want.is_empty() {
                    return Ok(());
                }
                if asked.elapsed() > ALIVE_EVERY {
                    asked = Instant::now();
                    let time = chrono::Utc::now().timestamp();
                    w.ask(ALIVE, json!({ "time": time }))?;
                    w.ask(STATE, json!({"userID": 0}))?;
                }
                if self.lock().connected {
                    self.keep_up(&mut w, &want, &mut pending)?;
                }
            }
            let Some(m) = w.next()? else { continue };
            heard = Instant::now();
            match m.id {
                HELLO => {
                    if !good(&m.body) {
                        return Err(words(&m.body));
                    }
                    hello = true;
                    w.ask(STATE, json!({"userID": 0}))?;
                }
                STATE => {
                    if m.body["s2c"]["qotLogined"] != true {
                        return Err(NOT_SIGNED_IN.into());
                    }
                    let mut s = self.lock();
                    s.connected = true;
                    s.said = None;
                }
                SUBSCRIBE => {
                    let Some(t) = pending.remove(&m.serial) else {
                        continue;
                    };
                    if !good(&m.body) {
                        let mut s = self.lock();
                        s.subscribed.remove(&t);
                        s.refused.insert(t, (Instant::now(), words(&m.body)));
                    }
                    if pending.is_empty() {
                        w.ask(SLOTS, json!({"isReqAllConn": true}))?;
                    }
                }
                SLOTS => {
                    let q = &m.body["s2c"];
                    self.lock().slots = q["totalUsedQuota"].as_i64().zip(q["remainQuota"].as_i64());
                }
                PUSHED_BOOK if good(&m.body) => {
                    if let Some((t, b)) = book_of(&m.body) {
                        let mut s = self.lock();
                        if s.subscribed.contains(&t) {
                            s.turn += 1;
                            let turn = s.turn;
                            s.books.insert(t, (turn, Arc::new(b)));
                        }
                    }
                }
                _ => {}
            }
        }
    }

    /// Subscribes what is newly shown and lets go what no longer is.
    fn keep_up(
        &self,
        w: &mut Wire,
        want: &BTreeSet<String>,
        pending: &mut HashMap<u32, String>,
    ) -> Result<(), String> {
        let (new, gone) = {
            let mut s = self.lock();
            s.refused
                .retain(|t, (at, _)| want.contains(t) && at.elapsed() < REFUSED_FOR);
            let gone: Vec<String> = s.subscribed.difference(want).cloned().collect();
            for t in &gone {
                s.subscribed.remove(t);
                s.books.remove(t);
            }
            let new: Vec<String> = want
                .iter()
                .filter(|t| !s.subscribed.contains(*t) && !s.refused.contains_key(*t))
                .cloned()
                .collect();
            s.subscribed.extend(new.iter().cloned());
            (new, gone)
        };
        for t in gone {
            w.ask(SUBSCRIBE, subscribe(&t, false))?;
        }
        for t in new {
            let n = w.ask(SUBSCRIBE, subscribe(&t, true))?;
            pending.insert(n, t);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::net::UnixListener;

    use super::*;

    fn push(ticker: &str, bid: f64) -> Value {
        json!({"retType": 0, "s2c": {
            "security": {"market": 11, "code": ticker},
            "orderBookBidList": [
                {"price": bid - 0.01, "volume": "900", "orederCount": 0},
                {"price": bid, "volume": "300", "orederCount": 0},
                {"price": bid - 0.02, "volume": "0", "orederCount": 0},
            ],
            "orderBookAskList": [
                {"price": bid + 0.02, "volume": 500, "orederCount": 0},
                {"price": bid + 0.01, "volume": "200", "orederCount": 0},
            ],
            "svrRecvTimeBidTimestamp": 1766563200.25,
            "svrRecvTimeAskTimestamp": 1766563201.5,
        }})
    }

    fn read(link: &mut UnixStream) -> Option<(u32, u32, Value)> {
        let mut head = [0u8; HEAD];
        link.read_exact(&mut head).ok()?;
        let four = |at: usize| u32::from_le_bytes(head[at..at + 4].try_into().unwrap());
        let mut body = vec![0u8; four(12) as usize];
        link.read_exact(&mut body).ok()?;
        assert_eq!(&head[16..36], Sha1::digest(&body).as_slice());
        Some((
            four(2),
            four(8),
            serde_json::from_slice(&body).expect("json"),
        ))
    }

    fn say(link: &mut UnixStream, id: u32, serial: u32, v: &Value) {
        let _ = link.write_all(&frame(id, serial, v.to_string().as_bytes()));
    }

    /// A stand-in gateway: answers like OpenD, refuses ZZZZ, and pushes a book per subscription.
    fn stand_in(dir: &Path, signed_in: bool, links: usize) -> (PathBuf, Arc<Mutex<Vec<Value>>>) {
        let place = dir.join("gw.sock");
        let l = UnixListener::bind(&place).unwrap();
        let seen = Arc::new(Mutex::new(vec![]));
        let log = seen.clone();
        std::thread::spawn(move || {
            for n in 0..links {
                let (mut link, _) = l.accept().unwrap();
                while let Some((id, serial, v)) = read(&mut link) {
                    match id {
                        HELLO => say(&mut link, id, serial, &json!({"retType": 0, "s2c": {}})),
                        STATE => say(
                            &mut link,
                            id,
                            serial,
                            &json!({"retType": 0, "s2c": {"qotLogined": signed_in}}),
                        ),
                        SUBSCRIBE => {
                            log.lock().unwrap().push(v["c2s"].clone());
                            let t = v["c2s"]["securityList"][0]["code"].as_str().unwrap();
                            if t == "ZZZZ" {
                                let no = json!({"retType": -1, "retMsg": "Unknown stock. ZZZZ"});
                                say(&mut link, id, serial, &no);
                                continue;
                            }
                            say(&mut link, id, serial, &json!({"retType": 0}));
                            say(&mut link, PUSHED_BOOK, 0, &push(t, 10.0 + n as f64));
                            if n + 1 < links {
                                std::thread::sleep(Duration::from_millis(300));
                                break;
                            }
                        }
                        SLOTS => say(
                            &mut link,
                            id,
                            serial,
                            &json!({"retType": 0, "s2c": {"totalUsedQuota": 1, "remainQuota": 99}}),
                        ),
                        _ => {}
                    }
                }
            }
        });
        (place, seen)
    }

    fn until(what: &str, f: impl Fn() -> bool) {
        let t = Instant::now();
        while !f() {
            assert!(t.elapsed() < Duration::from_secs(10), "waited for {what}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn a_pushed_book_is_read_best_first_with_sizes_written_as_text() {
        let (t, b) = book_of(&push("abcd", 10.0)).unwrap();
        assert_eq!(t, "ABCD");
        assert_eq!(
            b.bids,
            vec![
                Level {
                    price: 10.0,
                    size: 300.0
                },
                Level {
                    price: 9.99,
                    size: 900.0
                }
            ]
        );
        assert_eq!(b.asks[0].size, 200.0);
        assert_eq!(b.time_ms, Some(1766563201500));
        let mut other = push("ABCD", 10.0);
        other["s2c"]["security"]["market"] = json!(1);
        assert!(book_of(&other).is_none());
        assert!(book_of(&json!({})).is_none());
    }

    #[test]
    fn a_shown_symbol_is_subscribed_alone_and_its_book_is_seen() {
        let d = tempfile::tempdir().unwrap();
        let (place, seen) = stand_in(d.path(), true, 1);
        let g = Gateway::default();
        g.use_place(place);
        g.want("abcd");
        g.want("ZZZZ");
        g.want("not a symbol");
        until("the book", || g.look("ABCD").book.is_some());
        until("the refusal", || g.look("ZZZZ").said.is_some());
        until("the slots", || g.status()["slots"]["left"] == 99);
        let l = g.look("abcd");
        assert!(l.connected && l.said.is_none() && l.turn > 0);
        assert_eq!(l.book.unwrap().bids[0].price, 10.0);
        let z = g.look("ZZZZ");
        assert!(z.book.is_none());
        assert_eq!(
            z.said.unwrap(),
            "Moomoo's gateway said: Unknown stock. ZZZZ"
        );
        for c in seen.lock().unwrap().iter() {
            assert_eq!(c["subTypeList"], json!([2]));
            assert_eq!(c["securityList"].as_array().unwrap().len(), 1);
        }
    }

    #[test]
    fn a_lost_link_shows_no_book_and_comes_back_with_a_new_one() {
        let d = tempfile::tempdir().unwrap();
        let (place, _) = stand_in(d.path(), true, 2);
        let g = Gateway::default();
        g.use_place(place);
        g.want("ABCD");
        until("the first book", || g.look("ABCD").book.is_some());
        until("the lost link", || !g.look("ABCD").connected);
        let l = g.look("ABCD");
        assert!(l.book.is_none());
        assert_eq!(l.said.as_deref(), Some(NOT_REACHED));
        until("the next book", || {
            g.look("ABCD").book.is_some_and(|b| b.bids[0].price == 11.0)
        });
    }

    #[test]
    fn a_gateway_that_is_away_or_signed_out_is_said() {
        let d = tempfile::tempdir().unwrap();
        let g = Gateway::default();
        g.use_place(d.path().join("none.sock"));
        g.want("ABCD");
        until("the words", || g.look("ABCD").said.is_some());
        assert_eq!(g.look("ABCD").said.as_deref(), Some(NOT_REACHED));

        let (place, seen) = stand_in(d.path(), false, 1);
        let g = Gateway::default();
        g.use_place(place);
        g.want("ABCD");
        until("the words", || g.look("ABCD").said.is_some());
        assert_eq!(g.look("ABCD").said.as_deref(), Some(NOT_SIGNED_IN));
        assert!(seen.lock().unwrap().is_empty());
    }

    #[test]
    fn it_can_ask_for_market_data_only() {
        assert_eq!(ASKS, [1001, 1002, 1004, 3001, 3003]);
    }
}
