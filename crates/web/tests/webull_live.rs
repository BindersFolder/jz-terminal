use std::collections::VecDeque;
use std::path::Path;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use alerts::FakeMessenger;
use axum::http::StatusCode;
use chrono::NaiveDate;
use engine::calendar;
use serde_json::{Value, json};
use store::Store;
use webull::fake::{CASH_ACCOUNT, Fake, NextPlace};

#[path = "common/world.rs"]
#[allow(dead_code)]
mod common;
#[path = "webull/exits.rs"]
mod exits;
#[path = "common/router.rs"]
#[allow(dead_code)]
mod router;
use common::{PASSWORD, Port};

const APP_KEY: &str = "WBTESTAPPKEY00000001";
const APP_SECRET: &str = "SECRETwebullTEST0001abcdefghijklmnopqrstu";
const LIVE_KEY: &str = "WBLIVEAPPKEY00000002";
const LIVE_SECRET: &str = "SECRETwebullLIVE0002zyxwvutsrqponmlkjihgf";
/// The paper keys' name on Setup.
const LOGIN: &str = "webull";

type TestApp = common::App;

struct Pause {
    call: webull::Call,
    entered: tokio::sync::oneshot::Sender<()>,
    release: std::sync::mpsc::Receiver<()>,
}

type Hook = Box<dyn FnOnce() + Send>;

struct Peek {
    fake: Arc<Fake>,
    store: Arc<Store>,
    at_post: Mutex<Vec<String>>,
    pause: Mutex<Option<Pause>>,
    fail_once: Mutex<Option<webull::Call>>,
    on_call: Mutex<Option<(webull::Call, Hook)>>,
    /// Every request of this call is answered this much later.
    delay: Mutex<Option<(webull::Call, Duration)>>,
}

fn peek_of(fake: &Arc<Fake>, store: &Arc<Store>) -> Arc<Peek> {
    Arc::new(Peek {
        fake: fake.clone(),
        store: store.clone(),
        at_post: Mutex::new(vec![]),
        pause: Mutex::new(None),
        fail_once: Mutex::new(None),
        on_call: Mutex::new(None),
        delay: Mutex::new(None),
    })
}

impl webull::Transport for Peek {
    fn call(
        &self,
        req: &webull::Req,
        headers: &webull::Headers,
    ) -> Result<webull::Resp, webull::Fail> {
        let fail = {
            let mut g = self.fail_once.lock().unwrap();
            if g.as_ref().is_some_and(|c| *c == req.call) {
                g.take()
            } else {
                None
            }
        };
        if fail.is_some() {
            return Err(webull::Fail::Lost("read failed once".into()));
        }
        let hook = {
            let mut g = self.on_call.lock().unwrap();
            if g.as_ref().is_some_and(|(c, _)| *c == req.call) {
                g.take()
            } else {
                None
            }
        };
        if let Some((_, f)) = hook {
            f();
        }
        let delay = *self.delay.lock().unwrap();
        if let Some((c, d)) = delay
            && c == req.call
        {
            std::thread::sleep(d);
        }
        if req.call == webull::Call::Place {
            let text = req.body.as_deref().unwrap_or("{}");
            let b: Value = serde_json::from_str(text).unwrap();
            let cid = b["new_orders"][0]["client_order_id"]
                .as_str()
                .unwrap_or("")
                .to_string();
            let rows = self
                .store
                .query_json(
                    "SELECT status FROM webull_orders WHERE client_order_id = ?1",
                    &[&cid],
                )
                .unwrap();
            let status = rows
                .first()
                .and_then(|r| r["status"].as_str())
                .unwrap_or("none");
            self.at_post.lock().unwrap().push(status.to_string());
        }
        let pause = {
            let mut g = self.pause.lock().unwrap();
            if g.as_ref().is_some_and(|p| p.call == req.call) {
                g.take()
            } else {
                None
            }
        };
        if let Some(p) = pause {
            let _ = p.entered.send(());
            let _ = p.release.recv();
        }
        self.fake.call(req, headers)
    }
}

#[allow(dead_code)]
struct World {
    msgs: Arc<FakeMessenger>,
    app: TestApp,
    port: Arc<Port>,
    store: Arc<Store>,
    fake: Arc<Fake>,
    live: Arc<Fake>,
    schwab: Arc<schwab::fake::Fake>,
    peek: Arc<Peek>,
    live_peek: Arc<Peek>,
    /// Seconds the clock moves on when a client is made after a Send's take.
    after_take: Arc<AtomicI64>,
    offset: Arc<AtomicI64>,
    ticks: Arc<Mutex<VecDeque<i64>>>,
    cookie: Mutex<Option<String>>,
    seen: Mutex<String>,
    dir: tempfile::TempDir,
}

fn world() -> World {
    let dir = tempfile::tempdir().unwrap();
    common::project(dir.path());
    std::fs::write(
        dir.path().join(".env"),
        format!(
            "WEBULL{}={APP_KEY}\nWEBULL{}={APP_SECRET}\nWEBULL_LIVE{}={LIVE_KEY}\nWEBULL_LIVE{}={LIVE_SECRET}\n",
            "_APP_KEY", "_APP_SECRET", "_APP_KEY", "_APP_SECRET"
        ),
    )
    .unwrap();
    let offset = Arc::new(AtomicI64::new(0));
    let ticks = Arc::new(Mutex::new(VecDeque::new()));
    let store = Arc::new(Store::open_in_memory().unwrap());
    let port = Arc::new(Port::default());
    let msgs = Arc::new(FakeMessenger::new(1));
    let fake = Arc::new(Fake::sandbox());
    fake.check_signatures(APP_SECRET);
    let peek = peek_of(&fake, &store);
    let live = Arc::new(Fake::sandbox());
    live.check_signatures(LIVE_SECRET);
    let live_at = calendar::ny_time(NaiveDate::from_ymd_opt(2026, 12, 4).unwrap(), 10, 0);
    let live_off = offset.clone();
    live.use_clock(Arc::new(move || {
        (live_at + secs(live_off.load(Ordering::SeqCst))).timestamp_millis()
    }));
    let live_peek = peek_of(&live, &store);
    let after_take = Arc::new(AtomicI64::new(0));
    schwab::keep::save_fake_tokens(dir.path()).unwrap();
    let schwab = Arc::new(schwab::fake::Fake::full());
    let app = app_over(
        dir.path(),
        &store,
        (&offset, &ticks),
        &port,
        &msgs,
        (&peek, &live_peek),
        &after_take,
        &schwab,
    );
    World {
        msgs,
        schwab,
        app,
        port,
        store,
        fake,
        live,
        peek,
        live_peek,
        after_take,
        offset,
        ticks,
        cookie: Mutex::new(None),
        seen: Mutex::new(String::new()),
        dir,
    }
}

/// One run of the service over the store, the fakes and the clock: a second is a restart.
#[allow(clippy::too_many_arguments)]
fn app_over(
    dir: &Path,
    store: &Arc<Store>,
    (offset, ticks): (&Arc<AtomicI64>, &Arc<Mutex<VecDeque<i64>>>),
    port: &Arc<Port>,
    msgs: &Arc<FakeMessenger>,
    (peek, live_peek): (&Arc<Peek>, &Arc<Peek>),
    after_take: &Arc<AtomicI64>,
    schwab: &Arc<schwab::fake::Fake>,
) -> TestApp {
    let at = calendar::ny_time(NaiveDate::from_ymd_opt(2026, 12, 4).unwrap(), 10, 0);
    let o = offset.clone();
    let t = ticks.clone();
    let clock: engine::Clock = Arc::new(move || {
        let n = t
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or_else(|| o.load(Ordering::SeqCst));
        at + secs(n)
    });
    let app = common::app(dir, store, port, msgs, clock);
    let t: Arc<dyn webull::Transport> = peek.clone();
    let make: web::webull_ticket::Maker = Arc::new(move |k| webull::Client::with(k, t.clone()));
    app.webull.use_client(make);
    let lt: Arc<dyn webull::Transport> = live_peek.clone();
    let (jump, kept, clock_at) = (after_take.clone(), store.clone(), offset.clone());
    let make_live: web::webull_ticket::Maker = Arc::new(move |k| {
        let taken = kept
            .query_json(
                "SELECT id FROM webull_live_orders WHERE status = 'sending'",
                &[],
            )
            .unwrap();
        if !taken.is_empty() {
            clock_at.fetch_add(jump.swap(0, Ordering::SeqCst), Ordering::SeqCst);
        }
        webull::Client::with_mode(webull::Mode::Live, k, lt.clone())
    });
    app.webull.use_live_client(make_live);
    app.webull.use_read_back_after(Duration::from_millis(0));
    app.schwab.use_client(schwab::Client::with(schwab.clone()));
    app
}

fn secs(n: i64) -> chrono::Duration {
    chrono::Duration::seconds(n)
}

impl World {
    async fn call(
        &self,
        method: &str,
        path: &str,
        body: Option<Value>,
        cookie: bool,
    ) -> (StatusCode, Value) {
        let c = self.cookie.lock().unwrap().clone().filter(|_| cookie);
        let req = common::request(method, path, body, c);
        let got = common::answer(&self.app, req, &self.cookie).await;
        self.seen.lock().unwrap().push_str(&got.text);
        (got.status, got.json())
    }

    async fn post(&self, path: &str, body: Value) -> (StatusCode, Value) {
        self.call("POST", path, Some(body), true).await
    }

    /// A GET answered, whatever it started after its answer still running.
    async fn get_now(&self, path: &str) -> (StatusCode, Value) {
        self.call("GET", path, None, true).await
    }

    /// A GET, then the coin read-back it started after its answer, done.
    async fn get(&self, path: &str) -> (StatusCode, Value) {
        let out = self.call("GET", path, None, true).await;
        self.app.webull.coin_reads_done().await;
        out
    }

    async fn set_up(&self) {
        let (s, v) = self
            .post("/api/setup/password", json!({"password": PASSWORD}))
            .await;
        assert_eq!(s, StatusCode::OK, "{v}");
    }

    fn spy_quote(&self, last: f64, bid: f64, ask: f64, age: i64) {
        self.quote_of("SPY", last, bid, ask, age);
    }

    fn quote_of(&self, symbol: &str, last: f64, bid: f64, ask: f64, age: i64) {
        self.quote_aged(symbol, (last, age), (bid, ask, age));
    }

    /// Schwab's quote, its last trade and its bid and ask each as old as said.
    fn quote_aged(
        &self,
        symbol: &str,
        (last, traded): (f64, i64),
        (bid, ask, age): (f64, f64, i64),
    ) {
        let ms = |age| (self.now() - secs(age)).timestamp_millis();
        let (q, t) = (ms(age), ms(traded));
        self.schwab.answer(
            schwab::QUOTES_PATH,
            200,
            &format!(
                r#"{{"{symbol}":{{"assetMainType":"EQUITY","symbol":"{symbol}","realtime":true,"quote":{{"lastPrice":{last},"bidPrice":{bid},"askPrice":{ask},"quoteTime":{q},"tradeTime":{t}}}}}}}"#
            ),
        );
        web::webull_ticket::clear_quotes(&self.app);
    }

    /// The same as Webull's own snapshot, with none of Schwab's for the symbol.
    fn snapshot_aged(
        &self,
        symbol: &str,
        (last, traded): (f64, i64),
        (bid, ask, age): (f64, f64, i64),
    ) {
        let ms = |age| (self.now() - secs(age)).timestamp_millis();
        self.live.quote(symbol, last, bid, ask, ms(age));
        self.live.traded_at(symbol, ms(traded));
        self.schwab.answer(schwab::QUOTES_PATH, 200, "{}");
        web::webull_ticket::clear_quotes(&self.app);
    }

    fn now(&self) -> chrono::DateTime<chrono::Utc> {
        calendar::ny_time(NaiveDate::from_ymd_opt(2026, 12, 4).unwrap(), 10, 0)
            + secs(self.offset.load(Ordering::SeqCst))
    }

    fn later(&self, secs: i64) {
        self.offset.fetch_add(secs, Ordering::SeqCst);
    }

    fn clock_ticks(&self, ticks: &[i64]) {
        self.ticks.lock().unwrap().extend(ticks.iter().copied());
    }

    async fn approve(&self, ends_in_s: i64) {
        self.app.webull.forget_last_ask();
        let (s, v) = self
            .post("/api/webull/live/access", json!({"confirm": true}))
            .await;
        assert_eq!(s, StatusCode::OK, "{v}");
        assert_eq!(v["access"]["state"], "pending", "{v}");
        self.live
            .token_is("NORMAL", (self.now() + secs(ends_in_s)).timestamp_millis());
        let check = "/api/webull/live/access/check";
        let (s, mut v) = self.post(check, json!({})).await;
        assert_eq!(s, StatusCode::OK, "{v}");
        // One check in 3 seconds.
        for _ in 0..8 {
            if v["wait"] != true {
                break;
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
            v = self.post(check, json!({})).await.1;
        }
        assert_eq!(v["access"]["state"], "normal", "{v}");
    }

    async fn live_on(&self, on: bool) -> (StatusCode, Value) {
        self.post(
            "/api/webull/live/trading",
            json!({"on": on, "confirm": true, "password": PASSWORD}),
        )
        .await
    }

    async fn live_ready(&self) {
        self.set_up().await;
        self.approve(15 * 86_400).await;
        let (s, v) = self.live_on(true).await;
        assert_eq!(s, StatusCode::OK, "{v}");
        assert_eq!(v["on"], true, "{v}");
    }

    async fn preview(&self, b: Value) -> (StatusCode, Value) {
        self.post("/api/webull/live/preview", b).await
    }

    async fn held(&self, b: Value) -> String {
        let (s, v) = self.preview(b).await;
        assert_eq!(s, StatusCode::OK, "{v}");
        assert_eq!(v["live"], true, "{v}");
        v["ref"].as_str().unwrap().to_string()
    }

    async fn arm(&self, r: &str) -> (StatusCode, Value) {
        self.post("/api/webull/live/arm", json!({ "ref": r })).await
    }

    async fn send(&self, r: &str) -> (StatusCode, Value) {
        self.post("/api/webull/live/send", json!({ "ref": r }))
            .await
    }

    async fn confirm_send(&self, r: &str) -> (StatusCode, Value) {
        let (s, v) = self.arm(r).await;
        assert_eq!(s, StatusCode::OK, "{v}");
        self.send(r).await
    }

    fn places(&self, f: &Fake) -> usize {
        f.sent
            .lock()
            .unwrap()
            .iter()
            .filter(|s| s.method == "POST" && s.url.contains("/trading/orders/place"))
            .count()
    }

    fn live_rows(&self) -> Vec<serde_json::Map<String, Value>> {
        self.store
            .query_json("SELECT * FROM webull_live_orders ORDER BY id", &[])
            .unwrap()
    }

    /// The service starts again over the same store, accounts and clock.
    fn restart(&mut self) {
        self.app = app_over(
            self.dir.path(),
            &self.store,
            (&self.offset, &self.ticks),
            &self.port,
            &self.msgs,
            (&self.peek, &self.live_peek),
            &self.after_take,
            &self.schwab,
        );
    }
}

fn err(v: &Value) -> String {
    v["error"].as_str().unwrap_or("").to_string()
}

/// A coin sale's Send that did not fit by its read: stopped with its Preview still held.
fn kept_held(v: &Value) -> bool {
    v["still_held"] == true && err(v).contains("does not fit by this read")
}

fn buy_limit(qty: &str, price: &str) -> Value {
    json!({"symbol": "SPY", "side": "buy", "order_type": "limit", "qty": qty, "limit_price": price, "stop_price": "49.50"})
}

fn in_session(session: &str, qty: &str, price: &str) -> Value {
    let mut b = buy_limit(qty, price);
    b["session"] = json!(session);
    b
}

#[tokio::test]
async fn live_is_off_after_install_and_nothing_live_is_asked_while_off() {
    let w = world();
    w.set_up().await;
    let (_, v) = w.get("/api/webull/live/trading").await;
    assert_eq!(v["on"], false, "{v}");
    assert_eq!(v["cap"], 500, "{v}");
    assert_eq!(v["keys"], true, "{v}");
    assert_eq!(v["access"]["state"], "none", "{v}");
    let (s, v) = w.preview(buy_limit("1", "50")).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    assert!(err(&v).starts_with("Webull LIVE trading is off"), "{v}");
    for path in ["/api/webull/live/arm", "/api/webull/live/send"] {
        let (s, v) = w.post(path, json!({"ref": "abc"})).await;
        assert_eq!(s, StatusCode::BAD_REQUEST, "{path}");
        assert!(err(&v).contains("off"), "{path}: {v}");
    }
    assert!(w.live.sent.lock().unwrap().is_empty());
    assert!(w.fake.sent.lock().unwrap().is_empty());
    assert!(w.live_rows().is_empty());
}

#[tokio::test]
async fn on_needs_the_screen_a_confirm_the_proof_and_an_approved_token_and_off_is_one_tap() {
    let w = world();
    let (s, _) = w
        .call(
            "POST",
            "/api/webull/live/trading",
            Some(json!({"on": true, "confirm": true, "password": PASSWORD})),
            false,
        )
        .await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    w.set_up().await;
    let (s, v) = w.live_on(true).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    assert!(err(&v).contains("Request access"), "{v}");
    let (_, v) = w.post("/api/webull/live/access", json!({})).await;
    assert!(
        v["access"]["words"]
            .as_str()
            .unwrap()
            .contains("Approve it in your Webull app"),
        "{v}"
    );
    let (s, v) = w.live_on(true).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    assert!(err(&v).contains("waiting for your approval"), "{v}");
    let creates = w.live.sent.lock().unwrap().len();
    let (s, _) = w.post("/api/webull/live/access", json!({})).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    assert_eq!(w.live.sent.lock().unwrap().len(), creates);
    w.live
        .token_is("NORMAL", (w.now() + secs(15 * 86_400)).timestamp_millis());
    let (_, v) = w.post("/api/webull/live/access/check", json!({})).await;
    assert_eq!(v["access"]["state"], "normal", "{v}");
    assert!(
        v["access"]["words"]
            .as_str()
            .unwrap()
            .starts_with("Access until"),
        "{v}"
    );
    assert!(!v.to_string().contains(webull::fake::FAKE_TOKEN), "{v}");
    let (s, v) = w
        .post(
            "/api/webull/live/trading",
            json!({"on": true, "password": PASSWORD}),
        )
        .await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    assert!(err(&v).contains("confirm"), "{v}");
    let (s, _) = w
        .post(
            "/api/webull/live/trading",
            json!({"on": true, "confirm": true, "password": "not the password"}),
        )
        .await;
    assert_ne!(s, StatusCode::OK);
    assert_eq!(w.get("/api/webull/live/trading").await.1["on"], false);
    let (s, v) = w.live_on(true).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(w.get("/api/webull/live/trading").await.1["on"], true);
    assert_eq!(w.get("/api/webull/trading").await.1["on"], false);
    w.store
        .set_wpaper_trading(
            store::webull::Book::Live,
            true,
            "a script",
            "2026-12-04T15:00:00.000Z",
            "forged",
        )
        .unwrap();
    assert_eq!(w.get("/api/webull/live/trading").await.1["on"], false);
    w.live_on(true).await;
    let key = w.dir.path().join("data/seal.key");
    std::fs::remove_file(&key).unwrap();
    std::fs::create_dir(&key).unwrap();
    let (s, v) = w
        .post("/api/webull/live/trading", json!({"on": false}))
        .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(w.get("/api/webull/live/trading").await.1["on"], false);
    assert_eq!(w.places(&w.live), 0);
}

#[tokio::test]
async fn turning_live_on_clears_a_look_kept_while_off() {
    let w = world();
    w.live_ready().await;
    w.spy_quote(50.0, 49.99, 50.01, 1);
    w.live
        .next_place(webull::fake::NextPlace::LostBeforeKept("timed out".into()));
    let r = w.held(buy_limit("1", "50")).await;
    assert_eq!(w.confirm_send(&r).await.1["status"], "unclear");
    let (s, v) = w.live_on(false).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let (s, v) = w.get("/api/webull/live/ticket").await;
    assert_eq!(s, StatusCode::OK, "{v}");

    let balance_reads = || {
        w.live
            .sent
            .lock()
            .unwrap()
            .iter()
            .filter(|s| s.method == "GET" && s.url.contains("/trading/assets/balances/get"))
            .count()
    };
    let before = balance_reads();
    let (s, v) = w.live_on(true).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let (s, v) = w.get("/api/webull/live/ticket").await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(balance_reads(), before + 1, "the old look was reused");
}

#[tokio::test]
async fn a_token_past_its_end_stops_live_orders_and_live_data_with_a_plain_reason() {
    let w = world();
    w.set_up().await;
    w.approve(3 * 3600).await;
    let (s, _) = w.live_on(true).await;
    assert_eq!(s, StatusCode::OK);
    w.spy_quote(50.0, 49.99, 50.01, 1);
    let r = w.held(buy_limit("1", "50")).await;
    let (_, v) = w.get("/api/webull/live/access").await;
    assert_eq!(v["access"]["last_day"], true, "{v}");
    assert!(v["access"]["warn"].is_string(), "{v}");
    w.later(4 * 3600);
    w.spy_quote(50.0, 49.99, 50.01, 1);
    let (s, v) = w.preview(buy_limit("1", "50")).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    assert!(err(&v).contains("Webull access ended on"), "{v}");
    let (s, v) = w.arm(&r).await;
    if s == StatusCode::OK {
        let (s, v) = w.send(&r).await;
        assert_eq!(s, StatusCode::BAD_REQUEST, "{v}");
        assert!(err(&v).contains("Webull access ended on"), "{v}");
    } else {
        assert!(!err(&v).is_empty(), "{v}");
    }
    let (_, v) = w
        .get("/api/market/bars?symbol=SPY&source=webull&size=5m&span=1%20D")
        .await;
    assert!(
        v["problem"]
            .as_str()
            .unwrap()
            .contains("Webull access ended on"),
        "{v}"
    );
    let (_, v) = w.get("/api/webull/live/access").await;
    assert_eq!(v["access"]["state"], "ended", "{v}");
    assert_eq!(w.places(&w.live), 0);
}

#[tokio::test]
async fn the_live_limit_refuses_a_buy_over_it_and_raising_it_needs_confirm_and_proof() {
    let w = world();
    w.live_ready().await;
    w.spy_quote(50.0, 49.99, 50.01, 1);
    let (s, v) = w.preview(buy_limit("11", "50")).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    assert!(err(&v).contains("your live limit of $500"), "{v}");
    w.held(buy_limit("10", "50")).await;
    let (s, v) = w
        .post("/api/webull/live/cap", json!({"dollars": 100}))
        .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(w.get("/api/webull/live/trading").await.1["cap"], 100);
    let (s, _) = w.preview(buy_limit("3", "50")).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    let (s, v) = w.post("/api/webull/live/cap", json!({"dollars": 0})).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    assert!(err(&v).contains("1 or more"), "{v}");
    assert_eq!(w.get("/api/webull/live/trading").await.1["cap"], 100);
    for b in [
        json!({"dollars": 2000}),
        json!({"dollars": 2000, "from": 100, "password": PASSWORD}),
        json!({"dollars": 2000, "from": 500, "confirm": true, "password": PASSWORD}),
        json!({"dollars": 2000, "from": 100, "confirm": true, "password": "not it"}),
    ] {
        let (s, _) = w.post("/api/webull/live/cap", b.clone()).await;
        assert_ne!(s, StatusCode::OK, "{b}");
        assert_eq!(w.get("/api/webull/live/trading").await.1["cap"], 100, "{b}");
    }
    let (s, v) = w
        .post(
            "/api/webull/live/cap",
            json!({"dollars": 2000, "from": 100, "confirm": true, "password": PASSWORD}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(w.get("/api/webull/live/trading").await.1["cap"], 2000);
    w.held(buy_limit("30", "50")).await;
    assert_eq!(w.places(&w.live), 0);
}

/// The dollar limit is met again at Send, as it is then.
#[tokio::test]
async fn a_live_limit_lowered_after_the_preview_stops_the_send() {
    let w = world();
    w.live_ready().await;
    w.spy_quote(50.0, 49.99, 50.01, 1);
    let r = w.held(buy_limit("10", "50")).await;
    assert_eq!(w.arm(&r).await.0, StatusCode::OK);
    let (s, v) = w
        .post("/api/webull/live/cap", json!({"dollars": 100}))
        .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let (s, v) = w.send(&r).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{v}");
    assert!(err(&v).contains("no longer fits"), "{v}");
    assert_eq!(w.places(&w.live), 0);
}

#[tokio::test]
async fn a_live_send_needs_its_real_money_confirm_and_goes_only_to_the_live_account() {
    let w = world();
    w.live_ready().await;
    w.spy_quote(50.0, 49.99, 50.01, 1);
    let r = w.held(buy_limit("2", "50")).await;
    let (s, v) = w.send(&r).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    assert!(err(&v).contains("no real-money confirm"), "{v}");
    assert_eq!(w.places(&w.live), 0);
    let (s, v) = w.arm(&r).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert!(v["words"].as_str().unwrap().contains("REAL MONEY"), "{v}");
    w.later(61);
    w.spy_quote(50.0, 49.99, 50.01, 1);
    let (s, v) = w.send(&r).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{v}");
    assert_eq!(w.places(&w.live), 0);
    let r = w.held(buy_limit("2", "50")).await;
    let (s, v) = w.confirm_send(&r).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(w.places(&w.live), 1);
    assert_eq!(
        w.places(&w.fake),
        0,
        "a live order reached the paper account"
    );
    assert!(w.fake.sent.lock().unwrap().is_empty());
    let rows = w.live_rows();
    let row = rows
        .iter()
        .find(|x| x["preview_ref"] == r.as_str())
        .unwrap();
    assert!(
        row["client_order_id"]
            .as_str()
            .unwrap()
            .starts_with("jz-wl-"),
        "{row:?}"
    );
    assert!(
        w.store
            .query_json("SELECT * FROM webull_orders", &[])
            .unwrap()
            .is_empty()
    );
    let (s, _) = w.send(&r).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    assert_eq!(w.places(&w.live), 1);
    let id = row["id"].as_i64().unwrap();
    w.post("/api/webull/live/trading", json!({"on": false}))
        .await;
    let (s, v) = w.post("/api/webull/live/cancel", json!({"id": id})).await;
    assert_eq!(s, StatusCode::OK, "{v}");
}

#[tokio::test]
async fn a_live_buy_missing_from_held_is_refused_even_if_the_clock_rolls_back() {
    let w = world();
    w.live_ready().await;
    w.spy_quote(50.0, 49.99, 50.01, 1);
    let r = w.held(buy_limit("2", "50")).await;
    let (s, v) = w.arm(&r).await;
    assert_eq!(s, StatusCode::OK, "{v}");

    w.clock_ticks(&[0, 601, 0]);
    let (s, v) = w.send(&r).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{v}");
    assert!(err(&v).contains("10 minutes are over"), "{v}");
    assert_eq!(
        w.live_row(&r)["status"],
        "not_sent",
        "spent as it was refused"
    );
    assert_eq!(w.places(&w.live), 0);

    let (s, v) = w.send("0123456789abcdef").await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{v}");
    assert!(err(&v).starts_with("No Preview has this ref"), "{v}");
    assert_eq!(w.places(&w.live), 0);
}

#[tokio::test]
async fn a_409_on_a_live_place_is_read_back_and_kept_sent_never_refused() {
    let w = world();
    w.live_ready().await;
    w.spy_quote(50.0, 49.99, 50.01, 1);
    w.live.next_place(webull::fake::NextPlace::KeptThen(409));
    let r = w.held(buy_limit("2", "50")).await;
    let (s, v) = w.confirm_send(&r).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["status"], "sent", "{v}");
    let rows = w.live_rows();
    let row = rows
        .iter()
        .find(|x| x["preview_ref"] == r.as_str())
        .unwrap();
    assert_eq!(row["status"], "sent", "{row:?}");
    assert_eq!(row["state"], "SUBMITTED", "{row:?}");
    assert_eq!(w.places(&w.live), 1);
}

impl World {
    fn live_row(&self, r: &str) -> serde_json::Map<String, Value> {
        self.live_rows()
            .into_iter()
            .find(|x| x["preview_ref"] == r)
            .unwrap()
    }

    async fn shown(&self, r: &str) -> Value {
        let id = self.live_row(r)["id"].clone();
        let (s, v) = self.get("/api/webull/live/ticket").await;
        assert_eq!(s, StatusCode::OK, "{v}");
        v["orders"]
            .as_array()
            .unwrap()
            .iter()
            .find(|o| o["id"] == id)
            .cloned()
            .unwrap()
    }
}

impl World {
    async fn left_sending(&self, at_webull: bool) -> String {
        let r = self.held(buy_limit("1", "50")).await;
        assert_eq!(self.arm(&r).await.0, StatusCode::OK);
        let taken = self
            .store
            .wpaper_take(store::webull::Book::Live, &r, &store::stamp(self.now()))
            .unwrap();
        assert!(
            matches!(taken, store::webull::Taken::Sending(_)),
            "{taken:?}"
        );
        if at_webull {
            let row = self.live_row(&r);
            let c = webull::Client::with_mode(
                webull::Mode::Live,
                webull::Keys::live(LIVE_KEY, LIVE_SECRET).unwrap(),
                self.live.clone(),
            );
            let spec = webull::spec::OrderSpec::new(&webull::spec::Draft {
                symbol: "SPY",
                side: webull::shapes::Side::Buy,
                order_type: webull::spec::OrderType::Limit,
                quantity: "1",
                limit_price: Some("50.00"),
                ref_price: None,
                client_order_id: row["client_order_id"].as_str().unwrap(),
                session: webull::spec::TradingSession::Core,
            })
            .unwrap();
            let placed = c.place(row["account_id"].as_str().unwrap(), &spec);
            assert!(
                matches!(placed, webull::calls::Placed::Accepted { .. }),
                "{placed:?}"
            );
        }
        r
    }

    fn cid(&self, r: &str) -> String {
        self.live_row(r)["client_order_id"]
            .as_str()
            .unwrap()
            .to_string()
    }

    fn order_reads(&self) -> usize {
        self.live
            .sent
            .lock()
            .unwrap()
            .iter()
            .filter(|s| s.url.contains("/trading/orders/get"))
            .count()
    }
}

#[tokio::test]
async fn a_paced_client_reads_every_unclear_and_stuck_live_row() {
    let w = world();
    w.live_ready().await;
    w.spy_quote(50.0, 49.99, 50.01, 1);
    let mut never = vec![];
    for _ in 0..6 {
        w.live
            .next_place(webull::fake::NextPlace::LostBeforeKept("timed out".into()));
        let r = w.held(buy_limit("1", "50")).await;
        assert_eq!(w.confirm_send(&r).await.1["status"], "unclear");
        never.push(r);
    }
    w.live.lose(webull::Call::Order, "timed out");
    w.live
        .next_place(webull::fake::NextPlace::KeptButLost("timed out".into()));
    let ended = w.held(buy_limit("1", "50")).await;
    assert_eq!(w.confirm_send(&ended).await.1["status"], "unclear");
    w.live
        .next_place(webull::fake::NextPlace::KeptButLost("timed out".into()));
    let mut b = buy_limit("1", "50");
    b["account_id"] = json!(webull::fake::MARGIN_ACCOUNT);
    let open = w.held(b).await;
    assert_eq!(w.confirm_send(&open).await.1["status"], "unclear");
    w.live.answer_again(webull::Call::Order);
    w.live.move_to(&w.cid(&ended), "CANCELLED").unwrap();
    let stuck = w.left_sending(true).await;
    w.live.move_to(&w.cid(&stuck), "CANCELLED").unwrap();
    let places = w.places(&w.live);
    assert_eq!(places, 9);
    let (s, _) = w.live_on(false).await;
    assert_eq!(s, StatusCode::OK);

    let pace = webull::TestPace::default();
    let lt: Arc<dyn webull::Transport> = w.live.clone();
    let make: web::webull_ticket::Maker = Arc::new(move |k| {
        webull::Client::with_mode_paced(webull::Mode::Live, k, lt.clone(), &pace)
    });
    w.app.webull.use_live_client(make);

    w.later(61);
    let reads = w.order_reads();
    let (_, v) = w.get("/api/webull/live/ticket").await;
    assert!(v["problem"].is_null(), "{v}");
    assert_eq!(w.order_reads() - reads, 5, "{v}");
    assert_eq!(w.live_row(&stuck)["status"], "sent");
    assert_eq!(w.live_row(&stuck)["state"], "CANCELLED");
    assert_eq!(w.live_row(&open)["status"], "sent");
    assert_eq!(w.live_row(&open)["state"], "SUBMITTED");
    w.later(11);
    let (_, v) = w.get("/api/webull/live/ticket").await;
    assert!(v["problem"].is_null(), "{v}");
    assert_eq!(w.live_row(&ended)["status"], "sent");
    assert_eq!(w.live_row(&ended)["state"], "CANCELLED");
    for r in &never {
        assert_eq!(w.live_row(r)["status"], "unclear");
    }
    assert_eq!(w.places(&w.live), places);
}

#[tokio::test]
async fn a_live_unclear_row_past_a_day_says_it_is_no_longer_read() {
    let w = world();
    w.live_ready().await;
    w.spy_quote(50.0, 49.99, 50.01, 1);
    w.live
        .next_place(webull::fake::NextPlace::LostBeforeKept("timed out".into()));
    let r = w.held(buy_limit("1", "50")).await;
    assert_eq!(w.confirm_send(&r).await.1["status"], "unclear");
    w.live_on(false).await;
    w.later(11);
    assert_eq!(w.shown(&r).await["state"], "unclear");
    w.later(86_400);
    let reads = w.order_reads();
    let shown = w.shown(&r).await;
    assert_eq!(w.order_reads(), reads, "a row past a day was read");
    let state = shown["state"].as_str().unwrap();
    assert!(
        state.contains("no longer read") && state.contains("check the Webull app"),
        "{shown}"
    );
    let (s, v) = w
        .post(
            "/api/webull/live/cancel",
            json!({"id": w.live_row(&r)["id"]}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["ok"], false, "{v}");
    let words = v["words"].as_str().unwrap();
    assert!(
        words.contains("no longer read here: check the Webull app"),
        "{v}"
    );
    assert!(!words.contains("read again"), "{v}");
    assert_eq!(w.places(&w.live), 1);
}

#[tokio::test]
async fn with_the_switch_off_unclear_and_cancelled_live_orders_are_still_read_to_their_end() {
    let w = world();
    w.live_ready().await;
    w.spy_quote(50.0, 49.99, 50.01, 1);
    w.live.lose(webull::Call::Order, "timed out");
    w.live
        .next_place(webull::fake::NextPlace::KeptButLost("timed out".into()));
    let a = w.held(buy_limit("1", "50")).await;
    assert_eq!(w.confirm_send(&a).await.1["status"], "unclear");
    w.live
        .next_place(webull::fake::NextPlace::LostBeforeKept("timed out".into()));
    let b = w.held(buy_limit("1", "50")).await;
    assert_eq!(w.confirm_send(&b).await.1["status"], "unclear");
    let c = w.held(buy_limit("1", "50")).await;
    assert_eq!(w.confirm_send(&c).await.1["status"], "sent");
    let (s, v) = w.live_on(false).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["on"], false, "{v}");

    let (s, v) = w
        .post(
            "/api/webull/live/cancel",
            json!({"id": w.live_row(&b)["id"]}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["ok"], false, "{v}");
    assert!(
        v["words"].as_str().unwrap().contains("not known yet"),
        "{v}"
    );
    let (s, v) = w
        .post(
            "/api/webull/live/cancel",
            json!({"id": w.live_row(&a)["id"]}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["ok"], true, "{v}");
    let (s, v) = w
        .post(
            "/api/webull/live/cancel",
            json!({"id": w.live_row(&c)["id"]}),
        )
        .await;
    assert_eq!(v["ok"], true, "{s} {v}");
    assert_eq!(w.shown(&c).await["state"], "cancel asked");

    for r in [&a, &c] {
        let cid = w.live_row(r)["client_order_id"]
            .as_str()
            .unwrap()
            .to_string();
        w.live.move_to(&cid, "CANCELLED").unwrap();
    }
    w.live.answer_again(webull::Call::Order);
    w.later(11);
    let shown = w.shown(&a).await;
    assert_eq!(shown["status"], "sent", "{shown}");
    assert_eq!(shown["state"], "CANCELLED", "{shown}");
    assert_eq!(w.shown(&c).await["state"], "CANCELLED");
    assert_eq!(w.live_row(&b)["status"], "unclear");
    assert_eq!(w.places(&w.live), 3);
}

#[tokio::test]
async fn a_limit_changed_in_webulls_own_app_is_the_one_shown_and_the_row_keeps_what_was_sent() {
    let w = world();
    w.live_ready().await;
    w.spy_quote(50.0, 49.99, 50.01, 1);
    let r = w.held(buy_limit("2", "50")).await;
    assert_eq!(w.confirm_send(&r).await.1["status"], "sent");
    w.later(11);
    let v = w.shown(&r).await;
    assert_eq!(v["limit_price"], "50", "{v}");

    let cid = w.live_row(&r)["client_order_id"]
        .as_str()
        .unwrap()
        .to_string();
    w.live.reprice(&cid, "50.25").unwrap();
    w.later(11);
    let v = w.shown(&r).await;
    assert_eq!(v["limit_price"], "50.25", "{v}");
    assert!(v["words"].as_str().unwrap().contains("50.25"), "{v}");
    assert_eq!(v["working"], true, "{v}");
    assert_eq!(w.live_row(&r)["limit_price"], "50");
    let (_, d) = w.get_now("/api/accounts").await;
    let works = d["accounts"].as_array().unwrap().iter();
    let works = works.filter_map(|a| a["working"].as_array()).flatten();
    let prices: Vec<_> = works.map(|o| o["price"].as_f64()).collect();
    assert_eq!(prices, [Some(50.25)], "{d}");

    w.live.fill(&cid, 2.0, 50.2).unwrap();
    w.later(11);
    let v = w.shown(&r).await;
    assert_eq!(v["state"], "FILLED", "{v}");
    assert_eq!(
        v["limit_price"], "50.25",
        "a fill over the limit it was sent with: {v}"
    );
}

#[tokio::test]
async fn with_the_switch_off_the_ticket_says_why_live_orders_are_not_being_read() {
    let w = world();
    w.live_ready().await;
    w.spy_quote(50.0, 49.99, 50.01, 1);
    w.live
        .next_place(webull::fake::NextPlace::LostBeforeKept("timed out".into()));
    let a = w.held(buy_limit("1", "50")).await;
    assert_eq!(w.confirm_send(&a).await.1["status"], "unclear");
    let (s, _) = w.live_on(false).await;
    assert_eq!(s, StatusCode::OK);
    w.later(11);
    let (_, v) = w.get("/api/webull/live/ticket").await;
    assert_eq!(v["on"], false, "{v}");
    assert!(v["problem"].is_null(), "{v}");
    std::fs::remove_file(w.dir.path().join("data/webull_live/token.key")).unwrap();
    for c in [
        webull::Call::Balance,
        webull::Call::Positions,
        webull::Call::OpenOrders,
        webull::Call::Order,
    ] {
        w.live.lose(c, "401 the access token is not valid");
    }
    w.later(11);
    let (_, v) = w.get("/api/webull/live/ticket").await;
    let p = v["problem"].as_str().unwrap_or_default().to_string();
    assert!(p.contains("Live orders could not be read"), "{v}");
    assert!(p.contains("401 the access token is not valid"), "{v}");
    assert!(p.contains("access token file is missing"), "{v}");
    assert_eq!(w.live_row(&a)["status"], "unclear");
    std::fs::write(
        w.dir.path().join(".env"),
        format!(
            "WEBULL{}={APP_KEY}\nWEBULL{}={APP_SECRET}\n",
            "_APP_KEY", "_APP_SECRET"
        ),
    )
    .unwrap();
    w.later(11);
    let (_, v) = w.get("/api/webull/live/ticket").await;
    let p = v["problem"].as_str().unwrap_or_default().to_string();
    assert!(p.contains("Live orders are not being read"), "{v}");
    assert!(p.contains("station vendor-key webull-live"), "{v}");
    assert_eq!(w.places(&w.live), 1);
}

#[tokio::test]
async fn a_live_row_left_sending_is_read_back_a_minute_on_only_while_no_send_is_on_its_way() {
    let w = world();
    w.live_ready().await;
    w.spy_quote(50.0, 49.99, 50.01, 1);
    let mut refs = vec![];
    for _ in 0..2 {
        let r = w.held(buy_limit("1", "50")).await;
        assert_eq!(w.arm(&r).await.0, StatusCode::OK);
        let taken = w
            .store
            .wpaper_take(store::webull::Book::Live, &r, &store::stamp(w.now()))
            .unwrap();
        assert!(
            matches!(taken, store::webull::Taken::Sending(_)),
            "{taken:?}"
        );
        refs.push(r);
    }
    let row = w.live_row(&refs[0]);
    let c = webull::Client::with_mode(
        webull::Mode::Live,
        webull::Keys::live(LIVE_KEY, LIVE_SECRET).unwrap(),
        w.live.clone(),
    );
    let spec = webull::spec::OrderSpec::new(&webull::spec::Draft {
        symbol: "SPY",
        side: webull::shapes::Side::Buy,
        order_type: webull::spec::OrderType::Limit,
        quantity: "1",
        limit_price: Some("50.00"),
        ref_price: None,
        client_order_id: row["client_order_id"].as_str().unwrap(),
        session: webull::spec::TradingSession::Core,
    })
    .unwrap();
    let placed = c.place(row["account_id"].as_str().unwrap(), &spec);
    assert!(
        matches!(placed, webull::calls::Placed::Accepted { .. }),
        "{placed:?}"
    );
    let statuses = |w: &World| {
        refs.iter()
            .map(|r| w.live_row(r)["status"].as_str().unwrap().to_string())
            .collect::<Vec<_>>()
    };
    w.later(30);
    w.get("/api/webull/live/ticket").await;
    assert_eq!(statuses(&w), ["sending", "sending"]);
    w.later(31);
    let turn = w.app.webull.hold_sends().await;
    w.get("/api/webull/live/ticket").await;
    assert_eq!(statuses(&w), ["sending", "sending"]);
    drop(turn);
    w.later(11);
    w.get("/api/webull/live/ticket").await;
    assert_eq!(statuses(&w), ["sent", "unclear"]);
    assert_eq!(w.live_row(&refs[0])["state"], "SUBMITTED");
    assert!(
        w.live_row(&refs[1])["answer"]
            .as_str()
            .unwrap()
            .contains("could not be kept"),
    );
    assert_eq!(w.places(&w.live), 1);
}

#[tokio::test]
async fn a_live_market_order_is_refused_while_the_regular_session_is_closed() {
    let w = world();
    w.live_ready().await;
    let market = |side: &str| json!({"symbol": "SPY", "side": side, "order_type": "market", "qty": "1", "stop_price": "49.50"});
    w.later(5 * 3600 + 59 * 60 + 50);
    w.spy_quote(50.0, 49.99, 50.01, 1);
    let r = w.held(market("buy")).await;
    // Past the close, and inside the Preview quote's 15 seconds.
    w.later(12);
    w.spy_quote(50.0, 49.99, 50.01, 1);
    let (s, v) = w.confirm_send(&r).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{v}");
    assert!(
        err(&v)
            .contains("A live market order goes only while the market is open; use a limit order."),
        "{v}"
    );
    assert_eq!(w.live_row(&r)["status"], "not_sent");
    w.later(3600);
    w.spy_quote(50.0, 49.99, 50.01, 1);
    for side in ["buy", "sell"] {
        let (s, v) = w.preview(market(side)).await;
        assert_eq!(s, StatusCode::BAD_REQUEST, "{v}");
        assert!(err(&v).contains("use a limit order"), "{v}");
    }
    w.held(buy_limit("1", "50")).await;
    assert_eq!(w.places(&w.live), 0);
}

#[tokio::test]
async fn request_access_with_an_approved_token_kept_asks_its_confirm_first() {
    let w = world();
    w.set_up().await;
    w.approve(15 * 86_400).await;
    let creates = |w: &World| {
        w.live
            .sent
            .lock()
            .unwrap()
            .iter()
            .filter(|s| s.url.contains("/auth/tokens/create"))
            .count()
    };
    assert_eq!(creates(&w), 1);
    w.app.webull.forget_last_ask();
    let (s, v) = w.post("/api/webull/live/access", json!({})).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{v}");
    assert!(
        err(&v).contains("live data and live orders stop until you approve the new one"),
        "{v}"
    );
    assert_eq!(creates(&w), 1);
    let (_, v) = w.get("/api/webull/live/access").await;
    assert_eq!(v["access"]["state"], "normal", "{v}");
    let (s, v) = w
        .post("/api/webull/live/access", json!({"confirm": true}))
        .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["access"]["state"], "pending", "{v}");
    assert_eq!(creates(&w), 2);
}

#[tokio::test]
async fn overnight_market_and_a_send_after_the_session_are_refused_live_and_a_price_is_a_note() {
    let w = world();
    w.live_ready().await;
    w.later(7 * 3600);
    w.spy_quote(50.0, 49.99, 50.01, 1);
    let mut m = json!({"symbol": "SPY", "side": "buy", "order_type": "market", "qty": "1"});
    m["session"] = json!("overnight");
    let (s, _) = w.preview(m.clone()).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    m["session"] = json!("extended");
    let (s, _) = w.preview(m).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    let (s, v) = w.preview(in_session("extended", "2", "60.00")).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert!(
        v["facts"]
            .to_string()
            .contains("60.00 is 20% above the newest price, 50.00"),
        "{v}"
    );
    w.spy_quote(50.0, 49.99, 50.01, 61);
    let (s, v) = w.preview(in_session("extended", "2", "50.00")).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert!(v["facts"].to_string().contains("is 1 min 1 s old"), "{v}");
    w.later(2 * 3600 + 59 * 60);
    w.spy_quote(50.0, 49.99, 50.01, 1);
    let late = w.held(in_session("extended", "1", "50.00")).await;
    w.later(60);
    let (s, v) = w.confirm_send(&late).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{v}");
    assert!(err(&v).contains("Not sent"), "{v}");
    w.later(-3 * 3600);
    w.spy_quote(50.0, 49.99, 50.01, 30);
    let r = w.held(in_session("extended", "2", "50.00")).await;
    w.later(40);
    let (s, v) = w.confirm_send(&r).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(w.places(&w.live), 1);
}

#[tokio::test]
async fn webull_chart_bars_read_the_live_host_with_the_token_and_count_in_the_data_lane() {
    let w = world();
    w.set_up().await;
    let (_, v) = w
        .get("/api/market/bars?symbol=SPY&source=webull&size=5m&span=1%20D")
        .await;
    assert!(
        v["problem"].as_str().unwrap().contains("Request access"),
        "{v}"
    );
    w.approve(15 * 86_400).await;
    let (s, v) = w
        .get("/api/market/bars?symbol=SPY&source=webull&size=5m&span=1%20D&ext=1")
        .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["source"], "webull", "{v}");
    assert_eq!(v["bars"].as_array().unwrap().len(), 3, "{v}");
    assert_eq!(v["bars"][0]["volume"], 100.0, "{v}");
    assert!(
        v["bars"][2]["volume"].is_null(),
        "unknown volume shown as a number: {v}"
    );
    let bars = w
        .live
        .sent
        .lock()
        .unwrap()
        .iter()
        .find(|s| s.url.contains("/market-data/stocks/bars/list"))
        .map(|s| (s.url.clone(), s.body.clone()))
        .unwrap();
    assert!(
        bars.0.starts_with("https://api.") && !bars.0.contains("sandbox"),
        "{}",
        bars.0
    );
    assert!(
        bars.1.as_deref().unwrap().contains("PRE,RTH,ATH,OVN"),
        "{:?}",
        bars.1
    );
    let (s, _) = w
        .get("/api/market/bars?symbol=SPY&source=webull&size=10m&span=1%20D")
        .await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    let (_, v) = w.get("/api/data-budget").await;
    assert_eq!(v["webull"]["configured"], true, "{v}");
    assert_eq!(v["webull"]["panel_ceiling"], 150, "{v}");
    assert!(
        w.fake.sent.lock().unwrap().is_empty(),
        "data went to the sandbox"
    );
}

#[tokio::test]
async fn a_token_file_that_is_missing_open_to_others_or_changed_is_said_not_access_until() {
    let w = world();
    w.set_up().await;
    w.approve(15 * 86_400).await;
    let file = w.dir.path().join("data/webull_live/token.key");
    let state = || async {
        let (_, v) = w.get("/api/webull/live/access").await;
        v["access"].clone()
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
        let a = state().await;
        assert_eq!(a["state"], "unusable", "{a}");
        assert_eq!(a["usable"], false, "{a}");
        assert!(
            a["words"].as_str().unwrap().contains("read by others"),
            "{a}"
        );
        assert!(
            !a["words"].as_str().unwrap().contains("Access until"),
            "{a}"
        );
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    assert_eq!(state().await["state"], "normal");
    let kept = std::fs::read_to_string(&file).unwrap();
    std::fs::write(&file, "ffffffffffffffffffffffffffffffff").unwrap();
    let a = state().await;
    assert_eq!(a["state"], "unusable", "{a}");
    assert!(
        a["words"].as_str().unwrap().contains("does not match"),
        "{a}"
    );
    std::fs::remove_file(&file).unwrap();
    let a = state().await;
    assert_eq!(a["state"], "unusable", "{a}");
    assert!(a["words"].as_str().unwrap().contains("missing"), "{a}");
    assert!(!w.seen.lock().unwrap().contains(kept.trim()));
}

#[tokio::test]
async fn forget_drops_the_record_even_when_the_token_file_cannot_be_deleted_and_says_so() {
    let w = world();
    w.set_up().await;
    w.approve(15 * 86_400).await;
    let file = w.dir.path().join("data/webull_live/token.key");
    std::fs::remove_file(&file).unwrap();
    std::fs::create_dir_all(file.join("x")).unwrap();
    let (s, v) = w.post("/api/webull/live/access/forget", json!({})).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["access"]["state"], "none", "{v}");
    assert_eq!(v["access"]["usable"], false, "{v}");
    assert!(
        v["warning"]
            .as_str()
            .unwrap()
            .contains("could not be deleted"),
        "{v}"
    );
    let w = world();
    w.set_up().await;
    w.approve(15 * 86_400).await;
    let file = w.dir.path().join("data/webull_live/token.key");
    assert!(file.exists());
    let (s, v) = w.post("/api/webull/live/access/forget", json!({})).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert!(v.get("warning").is_none(), "{v}");
    assert!(!file.exists());
}

#[tokio::test]
async fn live_morning_check_blocks_until_today_is_confirmed() {
    let w = world();
    w.live_ready().await;
    w.store
        .set_ticket_guard_daily(&store::TicketGuardDailyInput {
            morning_check_on: true,
            ..Default::default()
        })
        .unwrap();
    let (s, v) = w.preview(buy_limit("1", "50")).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{v}");
    assert!(err(&v).contains("Morning check not done"), "{v}");
    let (s, v) = w
        .post("/api/setup/ticket-guards/morning-check", json!({}))
        .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["morning_check_day"], "2026-12-04");
    let (s, v) = w.preview(buy_limit("1", "50")).await;
    assert_eq!(s, StatusCode::OK, "{v}");
}

#[tokio::test]
async fn the_loss_limit_holds_live_buys_as_a_percent() {
    let w = world();
    w.live_ready().await;
    w.store
        .set_ticket_guard_risk(&store::TicketGuardRiskInput {
            daily_loss_on: true,
            daily_loss_dollars: Some("20%"),
            ..Default::default()
        })
        .unwrap();
    w.live.set_cash(webull::fake::CASH_ACCOUNT, 801.0);
    w.live.day_result(webull::fake::CASH_ACCOUNT, "-199");
    let (s, v) = w.preview(buy_limit("1", "50")).await;
    assert_eq!(s, StatusCode::OK, "under the limit: {v}");
    w.live.set_cash(webull::fake::CASH_ACCOUNT, 800.0);
    w.live.day_result(webull::fake::CASH_ACCOUNT, "-200");
    let (s, v) = w.preview(buy_limit("1", "50")).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{v}");
    assert!(err(&v).contains("daily loss lockout (200/200)"), "{v}");
}

#[tokio::test]
async fn live_risk_guard_blocks_a_stale_market_quote() {
    let w = world();
    w.live_ready().await;
    w.store
        .set_ticket_guard_risk(&store::TicketGuardRiskInput {
            stale_quote_on: true,
            stale_quote_seconds: Some(1),
            ..Default::default()
        })
        .unwrap();
    w.spy_quote(50.0, 49.99, 50.0, 2);
    let body = json!({"symbol": "SPY", "side": "buy", "order_type": "market",
        "qty": "1", "stop_price": "49.00"});
    let (s, v) = w.preview(body.clone()).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{v}");
    assert!(err(&v).contains("stale quote (2s old"), "{v}");
    w.spy_quote(50.0, 49.99, 50.0, 0);
    let (s, v) = w.preview(body).await;
    assert_eq!(s, StatusCode::OK, "{v}");
}

fn buy_of(symbol: &str, price: &str) -> Value {
    json!({"symbol": symbol, "side": "buy", "order_type": "limit", "qty": "1",
        "limit_price": price, "stop_price": "9.00"})
}

/// Ten ABCD held at $10.00 in the live account, whose positions list gives `last` for it.
async fn holding(last: f64) -> World {
    let w = world();
    w.live_ready().await;
    w.live.hold(webull::fake::CASH_ACCOUNT, "ABCD", 10.0, 10.0);
    w.live.last_price("ABCD", last);
    w
}

async fn refused_below(w: &World, b: Value, at: &str) {
    let rows = w.live_rows().len();
    let (s, v) = w.preview(b).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{v}");
    let want = format!(
        "Refused: ABCD at {at} is below avg cost 10.00; no averaging down (Ticket guards)."
    );
    assert!(err(&v).contains(&want), "{v}");
    assert_eq!(w.live_rows().len(), rows, "a refused Preview was held");
}

async fn refused_at_send(w: &World, r: &str, at: &str) {
    let sent = w.places(&w.live);
    let (s, v) = w.confirm_send(r).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{v}");
    let want = format!("ABCD at {at} is below avg cost 10.00; no averaging down");
    assert!(err(&v).contains(&want), "{v}");
    assert!(err(&v).contains("Nothing was sent"), "{v}");
    assert_eq!(w.places(&w.live), sent);
}

fn extended(mut b: Value) -> Value {
    b["session"] = json!("extended");
    b
}

// No page is opened in these: the check goes by its own read, not by a look the page made.
#[tokio::test]
async fn a_live_buy_below_the_average_of_a_stock_held_is_refused_at_preview_and_at_send() {
    let w = holding(9.8).await;
    w.quote_of("ABCD", 9.8, 9.79, 9.81, 1);
    refused_below(&w, buy_of("ABCD", "9.81"), "9.80").await;
    let mut market = buy_of("ABCD", "9.81");
    market["order_type"] = json!("market");
    market.as_object_mut().unwrap().remove("limit_price");
    refused_below(&w, market, "9.80").await;

    w.quote_of("ABCD", 10.2, 10.19, 10.21, 1);
    let r = w.held(buy_of("ABCD", "10.21")).await;
    w.quote_of("ABCD", 9.9, 9.89, 9.91, 1);
    let (s, v) = w.confirm_send(&r).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{v}");
    assert!(
        err(&v).contains("ABCD at 9.90 is below avg cost 10.00; no averaging down"),
        "{v}"
    );
    assert!(err(&v).contains("Nothing was sent"), "{v}");
    assert_eq!(w.places(&w.live), 0);

    // A sale at the same price is no buy.
    let sale = json!({"symbol": "ABCD", "side": "sell", "order_type": "limit", "qty": "1",
        "limit_price": "9.89"});
    let (s, v) = w.preview(sale).await;
    assert_eq!(s, StatusCode::OK, "{v}");
}

#[tokio::test]
async fn a_live_buy_above_the_average_goes_and_the_next_is_checked_with_no_page_opened() {
    let w = holding(10.2).await;
    w.quote_of("ABCD", 10.2, 10.19, 10.2, 1);
    let r = w.held(buy_of("ABCD", "10.20")).await;
    let (s, v) = w.confirm_send(&r).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(w.places(&w.live), 1);
    let cid = w.live_row(&r)["client_order_id"].clone();
    w.live.fill(cid.as_str().unwrap(), 1.0, 10.2).unwrap();
    w.quote_of("ABCD", 9.7, 9.69, 9.71, 1);
    let (s, v) = w.preview(buy_of("ABCD", "9.71")).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{v}");
    assert!(
        err(&v).contains("ABCD at 9.70 is below avg cost 10.02"),
        "{v}"
    );
}

#[tokio::test]
async fn a_first_live_buy_is_never_averaging_down_and_the_switch_off_lets_one_go() {
    let w = holding(9.8).await;
    w.quote_of("WXYZ", 9.8, 9.79, 9.81, 1);
    let r = w.held(buy_of("WXYZ", "9.81")).await;
    let (s, v) = w.confirm_send(&r).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(w.places(&w.live), 1);

    w.quote_of("ABCD", 9.8, 9.79, 9.81, 1);
    refused_below(&w, buy_of("ABCD", "9.81"), "9.80").await;
    w.store.set_ticket_guards(true, false, None, None).unwrap();
    let r = w.held(buy_of("ABCD", "9.81")).await;
    let (s, v) = w.confirm_send(&r).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(w.places(&w.live), 2);
}

#[tokio::test]
async fn the_averaging_down_check_goes_by_the_quote_before_the_positions_own_price() {
    let w = holding(10.5).await;
    w.quote_of("ABCD", 9.8, 9.79, 9.81, 1);
    refused_below(&w, buy_of("ABCD", "9.81"), "9.80").await;
    w.live.last_price("ABCD", 9.5);
    w.quote_of("ABCD", 10.2, 10.19, 10.21, 1);
    w.held(buy_of("ABCD", "10.21")).await;

    // With no quote of now, the price Webull's list gives is all there is.
    w.quote_of("ABCD", 10.2, 10.19, 10.21, 60);
    refused_below(&w, buy_of("ABCD", "10.21"), "9.50").await;
    w.live.last_price("ABCD", 10.5);
    w.quote_of("ABCD", 9.8, 9.79, 9.81, 60);
    w.held(buy_of("ABCD", "10.21")).await;
}

#[tokio::test]
async fn after_hours_the_averaging_down_check_goes_by_the_sessions_quote() {
    let w = holding(10.5).await;
    w.later(7 * 3600);
    let extended = |price: &str| extended(buy_of("ABCD", price));
    w.quote_of("ABCD", 9.8, 9.79, 9.81, 1);
    refused_below(&w, extended("9.81"), "9.80").await;
    w.live.last_price("ABCD", 9.5);
    w.quote_of("ABCD", 10.2, 10.19, 10.21, 1);
    let r = w.held(extended("10.21")).await;
    w.quote_of("ABCD", 9.9, 9.89, 9.91, 1);
    let (s, v) = w.confirm_send(&r).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{v}");
    assert!(err(&v).contains("ABCD at 9.90 is below avg cost"), "{v}");
    assert_eq!(w.places(&w.live), 0);
}

const LONG_AGO: i64 = 40 * 60;

// The list's own price is set the other way each time, so none of these goes by it.
#[tokio::test]
async fn an_old_last_trade_counts_only_inside_the_bid_and_ask_of_now() {
    let w = holding(10.5).await;
    let down = ((10.05, LONG_AGO), (9.40, 9.45, 1));
    let up = ((9.95, LONG_AGO), (10.30, 10.32, 1));
    w.quote_aged("ABCD", down.0, down.1);
    refused_below(&w, buy_of("ABCD", "9.45"), "9.45").await;
    let mut market = buy_of("ABCD", "9.45");
    market["order_type"] = json!("market");
    market.as_object_mut().unwrap().remove("limit_price");
    refused_below(&w, market, "9.45").await;

    w.live.last_price("ABCD", 9.5);
    w.quote_aged("ABCD", up.0, up.1);
    let r = w.held(buy_of("ABCD", "10.32")).await;
    w.live.last_price("ABCD", 10.5);
    w.quote_aged("ABCD", down.0, down.1);
    refused_at_send(&w, &r, "9.45").await;

    w.live.last_price("ABCD", 9.5);
    w.quote_aged("ABCD", up.0, up.1);
    let r = w.held(buy_of("ABCD", "10.32")).await;
    let (s, v) = w.confirm_send(&r).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(w.places(&w.live), 1);
}

#[tokio::test]
async fn a_trade_of_now_is_never_held_to_an_old_bid_and_ask() {
    let w = holding(10.5).await;
    let down = ((9.80, 1), (10.30, 10.32, LONG_AGO));
    let up = ((10.20, 1), (9.40, 9.45, LONG_AGO));
    w.quote_aged("ABCD", down.0, down.1);
    refused_below(&w, buy_of("ABCD", "9.81"), "9.80").await;
    w.live.last_price("ABCD", 9.5);
    w.quote_aged("ABCD", up.0, up.1);
    let r = w.held(buy_of("ABCD", "10.21")).await;
    w.live.last_price("ABCD", 10.5);
    w.quote_aged("ABCD", down.0, down.1);
    refused_at_send(&w, &r, "9.80").await;
}

#[tokio::test]
async fn with_only_a_bid_the_last_trade_is_held_to_that() {
    let w = holding(9.5).await;
    w.quote_aged("ABCD", (9.95, LONG_AGO), (10.30, 0.0, 1));
    w.held(buy_of("ABCD", "10.32")).await;
}

// From Schwab's quote, and from Webull's own snapshot.
#[tokio::test]
async fn after_hours_the_sessions_last_trade_is_held_to_its_bid_and_ask_the_same_way() {
    for own in [false, true] {
        let w = holding(10.5).await;
        w.later(7 * 3600);
        let set = |q: ((f64, i64), (f64, f64, i64)), list: f64| {
            w.live.last_price("ABCD", list);
            if own {
                w.snapshot_aged("ABCD", q.0, q.1);
            } else {
                w.quote_aged("ABCD", q.0, q.1);
            }
        };
        let buy = |price: &str| extended(buy_of("ABCD", price));
        let old_trade_down = ((10.05, LONG_AGO), (9.40, 9.45, 1));
        let old_trade_up = ((9.95, LONG_AGO), (10.30, 10.32, 1));
        let old_sides_down = ((9.80, 1), (10.30, 10.32, LONG_AGO));
        let old_sides_up = ((10.20, 1), (9.40, 9.45, LONG_AGO));

        set(old_trade_down, 10.5);
        refused_below(&w, buy("9.45"), "9.45").await;
        set(old_trade_up, 9.5);
        let r = w.held(buy("10.32")).await;
        set(old_trade_down, 10.5);
        refused_at_send(&w, &r, "9.45").await;

        set(old_sides_down, 10.5);
        refused_below(&w, buy("9.81"), "9.80").await;
        set(old_sides_up, 9.5);
        let r = w.held(buy("10.21")).await;
        set(old_sides_down, 10.5);
        refused_at_send(&w, &r, "9.80").await;

        set(old_trade_up, 9.5);
        let r = w.held(buy("10.32")).await;
        let (s, v) = w.confirm_send(&r).await;
        assert_eq!(s, StatusCode::OK, "own {own}: {v}");
        assert_eq!(w.places(&w.live), 1);
    }
}

#[tokio::test]
async fn a_quote_slow_to_come_keeps_no_exit_waiting_and_leaves_the_next_read_free() {
    let w = holding(9.8).await;
    w.quote_of("ABCD", 10.2, 10.19, 10.21, 1);
    let buy = w.held(buy_of("ABCD", "10.21")).await;
    let mut sale = sell_limit(("qty", "1"), "10.19");
    sale["symbol"] = json!("ABCD");
    let sale = w.held(sale).await;
    for r in [&buy, &sale] {
        assert_eq!(w.arm(r).await.0, StatusCode::OK);
    }
    web::webull_ticket::clear_quotes(&w.app);
    let slow = Duration::from_secs(6);
    w.schwab.slow("GET", schwab::QUOTES_PATH, slow);
    let began = std::time::Instant::now();
    let ((s, v), (exit, sold)) = tokio::join!(w.send(&buy), async {
        tokio::time::sleep(Duration::from_millis(200)).await;
        (w.send(&sale).await, began.elapsed())
    });
    // With no quote in time, the price Webull's list gives decides.
    assert_eq!(s, StatusCode::BAD_REQUEST, "{v}");
    assert!(err(&v).contains("ABCD at 9.80 is below avg cost"), "{v}");
    assert_eq!(exit.0, StatusCode::OK, "{}", exit.1);
    assert_eq!(w.places(&w.live), 1);
    assert!(sold < Duration::from_secs(4), "the exit waited {sold:?}");

    // The read given up on is still out: the next one is asked at once and its quote used.
    w.schwab.slow("GET", schwab::QUOTES_PATH, Duration::ZERO);
    w.quote_of("ABCD", 10.2, 10.19, 10.21, 1);
    w.held(buy_of("ABCD", "10.21")).await;
    assert!(began.elapsed() < slow, "it waited for the read given up on");
}

#[tokio::test]
async fn the_live_view_gives_a_stock_held_its_last_price_and_the_average() {
    let w = holding(9.8).await;
    let (s, v) = w.get("/api/webull/live/ticket").await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let p = &v["positions"][0];
    assert_eq!(
        (&p["symbol"], &p["avg_cost"], &p["current_price"]),
        (&json!("ABCD"), &json!(10.0), &json!(9.8)),
        "{v}"
    );
}

#[tokio::test]
async fn live_ticket_guard_blocks_buy_without_stop() {
    let w = world();
    w.live_ready().await;
    let (s, v) = w
        .preview(json!({"symbol": "SPY", "side": "buy", "order_type": "limit", "qty": "1", "limit_price": "50"}))
        .await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{v}");
    assert!(err(&v).contains("requires a stop price"), "{v}");

    let mut bad_stop = buy_limit("1", "50");
    bad_stop["stop_price"] = json!("50.00");
    let (s, v) = w.preview(bad_stop).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{v}");
    assert!(err(&v).contains("below the entry price"), "{v}");
}

#[test]
fn live_keys_are_hidden_in_debug_and_display_and_never_the_sandbox_pair() {
    let k = webull::Keys::live(LIVE_KEY, LIVE_SECRET).unwrap();
    for text in [format!("{k:?}"), format!("{k}")] {
        assert!(
            !text.contains(LIVE_KEY) && !text.contains(LIVE_SECRET),
            "{text}"
        );
        assert!(!text.contains(&LIVE_SECRET[..8]), "{text}");
    }
    let paper = webull::Keys::new(APP_KEY, APP_SECRET).unwrap();
    assert_eq!(k.mode(), webull::Mode::Live);
    assert_eq!(paper.mode(), webull::Mode::Paper);
    let t: Arc<dyn webull::Transport> = Arc::new(Fake::sandbox());
    let c = webull::Client::with_mode(webull::Mode::Live, paper, t.clone());
    assert!(c.accounts().is_err(), "a live client took paper keys");
    let c = webull::Client::with(k, t);
    assert!(c.accounts().is_err(), "a paper client took live keys");
}

fn body_of<'a>(src: &'a str, name: &str) -> &'a str {
    let s = src
        .find(&format!("fn {name}"))
        .unwrap_or_else(|| panic!("fn {name}"));
    let rest = &src[s..];
    let e = rest
        .find("\n}\n")
        .or_else(|| rest.find("\n    }\n"))
        .unwrap();
    &rest[..e]
}

#[test]
fn the_live_client_exists_only_behind_the_switch_and_its_proof() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let ticket = std::fs::read_to_string(repo.join("crates/web/src/webull_ticket.rs")).unwrap();
    let market = std::fs::read_to_string(repo.join("crates/web/src/webull_market.rs")).unwrap();
    let made = |t: &str| t.matches("Client::for_mode(Mode::Live").count();
    assert_eq!(made(&ticket) + made(&market), 1);
    let client = body_of(&ticket, "webull_client(");
    let on = client.find("self.webull_on(mode)").unwrap();
    assert!(on < client.find("webull_client_any").unwrap());
    // The send runs through the shared flow (broker.rs); the take lives in the adapter.
    assert_eq!(ticket.matches("place_once").count(), 0);
    assert_eq!(ticket.matches(".place(").count(), 0);
    assert_eq!(ticket.matches(".place_in(").count(), 1);
    let send = body_of(&ticket, "send_in<");
    let a = send.find("app.webull_on(mode)").unwrap();
    let b = send.find("app.webull_client(mode)").unwrap();
    let c = send.find("crate::broker::send(").unwrap();
    assert!(a < b && b < c);
    let take = body_of(&ticket, "take(");
    assert!(take.contains("Taken::NotArmed"));
    assert!(take.contains(".wpaper_take_within("));
    assert!(take.contains("Taken::OverLimit"));
    assert!(!ticket.contains(".wpaper_take_while("));
    assert!(!ticket.contains(".wpaper_take("));
    let on = body_of(&ticket, "live_set_trading<");
    let p = on.find("WEBULL_LIVE_TRADING_ON").unwrap();
    assert!(p < on.find("write_switch(").unwrap());
    assert!(on.find("webull_client_any(Mode::Live, true)").unwrap() < p);
    assert_eq!(ticket.matches(".set_wpaper_trading(").count(), 1);
    assert!(body_of(&ticket, "write_switch<").contains(".set_wpaper_trading("));
    let cap = body_of(&ticket, "live_set_cap<");
    let p = cap.find("WEBULL_LIVE_CAP_RAISE").unwrap();
    assert!(p < cap.find("wlive_raise_cap").unwrap());
    assert!(cap.contains("b.from != Some(now)"));
    assert!(cap.contains(".wlive_raise_cap(b.dollars, now,"));
    for banned in [
        ".place(",
        ".place_in(",
        "place_turn",
        "place_once",
        "Call::Place",
        "wpaper_take",
        "wpaper_hold",
    ] {
        assert!(
            !market[..market.find("#[cfg(test)]").unwrap()].contains(banned),
            "{banned}"
        );
    }
}

#[tokio::test]
async fn thirty_one_ended_live_previews_leave_working_unclear_and_sending_orders_listed() {
    let w = world();
    w.live_ready().await;
    w.spy_quote(50.0, 49.99, 50.01, 1);
    let working = w.held(buy_limit("1", "50")).await;
    let (s, v) = w.confirm_send(&working).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    w.live
        .next_place(webull::fake::NextPlace::LostBeforeKept("timed out".into()));
    let unclear = w.held(buy_limit("1", "50")).await;
    assert_eq!(w.confirm_send(&unclear).await.1["status"], "unclear");
    let sending = w.left_sending(false).await;
    for _ in 0..31 {
        let r = w.held(buy_limit("1", "50")).await;
        let (s, v) = w.post("/api/webull/live/end", json!({ "ref": r })).await;
        assert_eq!(s, StatusCode::OK, "{v}");
        assert_eq!(w.live_row(&r)["status"], "ended");
    }
    let o = w.shown(&working).await;
    assert_eq!(o["working"], true, "its Cancel shows: {o}");
    assert_eq!(o["live"], true, "{o}");
    assert_eq!(w.shown(&unclear).await["status"], "unclear");
    assert_eq!(w.shown(&sending).await["status"], "sending");
    let (_, v) = w.get("/api/webull/live/ticket").await;
    assert!(
        v["orders"]
            .as_array()
            .unwrap()
            .iter()
            .all(|o| o["status"] != "ended"),
        "{v}"
    );
}

#[tokio::test]
async fn a_live_send_goes_at_the_newest_quote_however_old() {
    let w = world();
    w.live_ready().await;
    w.spy_quote(50.0, 49.99, 50.01, 1);
    let body = json!({"symbol": "SPY", "side": "buy", "order_type": "market",
        "qty": "1", "stop_price": "49.00"});
    let r = w.held(body.clone()).await;
    assert_eq!(w.arm(&r).await.0, StatusCode::OK);
    w.later(20);
    w.spy_quote(50.0, 49.99, 50.01, 0);
    let (s, v) = w.send(&r).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(w.places(&w.live), 1);

    // Its newest quote is 20 seconds old: it goes all the same.
    let old = w.held(body.clone()).await;
    assert_eq!(w.arm(&old).await.0, StatusCode::OK);
    w.later(20);
    let (s, v) = w.send(&old).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(w.places(&w.live), 2);

    // The cap is still checked at that newest price.
    let dear = w.held(body).await;
    assert_eq!(w.arm(&dear).await.0, StatusCode::OK);
    w.spy_quote(50_000.0, 49_999.0, 50_001.0, 20);
    let (s, v) = w.send(&dear).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{v}");
    assert!(err(&v).contains("no longer fits"), "{v}");
    assert_eq!(w.places(&w.live), 2);

    // Switched off since: a Send of the ref that went says it went, never that nothing did.
    let (s, v) = w.live_on(false).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let (s, v) = w.send(&r).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{v}");
    assert_eq!(v["ref_state"], "sent", "{v}");
    assert!(v.get("not_sent").is_none(), "{v}");
    assert_eq!(w.places(&w.live), 2);
}

fn market(size: (&str, &str)) -> Value {
    let mut b =
        json!({"symbol": "SPY", "side": "buy", "order_type": "market", "stop_price": "49.00"});
    b[size.0] = json!(size.1);
    b
}

const PRICED: [(&str, &str); 3] = [("qty", "1"), ("qty", "0.5"), ("percent", "20")];

#[tokio::test]
async fn a_live_quote_that_grows_old_while_a_preview_reads_is_said_to_be_old() {
    for size in PRICED {
        let w = world();
        w.live_ready().await;
        w.live.set_cash(webull::fake::CASH_ACCOUNT, 1000.0);
        w.spy_quote(50.0, 49.99, 50.01, 14);
        let o = w.offset.clone();
        w.schwab.meanwhile("GET", schwab::QUOTES_PATH, move || {
            o.fetch_add(2, Ordering::SeqCst);
        });
        let (s, v) = w.preview(market(size)).await;
        assert_eq!(s, StatusCode::OK, "{size:?}: {v}");
        let facts = v["facts"].to_string();
        assert!(facts.contains("This quote is "), "{size:?}: {facts}");
    }
}

#[tokio::test]
async fn a_live_quote_that_grows_old_during_send_goes_all_the_same() {
    for size in PRICED {
        // During the Send's account reads.
        let w = world();
        w.live_ready().await;
        w.live.set_cash(webull::fake::CASH_ACCOUNT, 1000.0);
        w.spy_quote(50.0, 49.99, 50.01, 1);
        let r = w.held(market(size)).await;
        assert_eq!(w.arm(&r).await.0, StatusCode::OK);
        w.later(11);
        w.spy_quote(50.0, 49.99, 50.01, 13);
        let o = w.offset.clone();
        *w.live_peek.on_call.lock().unwrap() = Some((
            webull::Call::Balance,
            Box::new(move || {
                o.fetch_add(4, Ordering::SeqCst);
            }),
        ));
        let (s, v) = w.send(&r).await;
        assert_eq!(s, StatusCode::OK, "{size:?}: {v}");
        assert_eq!(w.places(&w.live), 1, "{size:?}");

        // After the take, just before the broker is asked.
        let w = world();
        w.live_ready().await;
        w.live.set_cash(webull::fake::CASH_ACCOUNT, 1000.0);
        w.spy_quote(50.0, 49.99, 50.01, 1);
        let r = w.held(market(size)).await;
        assert_eq!(w.arm(&r).await.0, StatusCode::OK);
        w.later(12);
        w.spy_quote(50.0, 49.99, 50.01, 13);
        w.after_take.store(3, Ordering::SeqCst);
        let (_, v) = w.send(&r).await;
        assert_eq!(v["status"], "sent", "{size:?}: {v}");
        assert_eq!(w.places(&w.live), 1, "{size:?}");
    }
}

#[tokio::test]
async fn a_live_order_is_priced_only_from_a_real_time_bid_or_ask() {
    let w = world();
    w.live_ready().await;
    let t = w.now().timestamp_millis();
    for (realtime, fields) in [
        (
            true,
            format!(r#""lastPrice":50.0,"bidPrice":49.99,"quoteTime":{t},"tradeTime":{t}"#),
        ),
        (
            false,
            format!(
                r#""lastPrice":50.0,"bidPrice":49.99,"askPrice":50.01,"quoteTime":{t},"tradeTime":{t}"#
            ),
        ),
    ] {
        w.schwab.answer(
            schwab::QUOTES_PATH,
            200,
            &format!(
                r#"{{"SPY":{{"assetMainType":"EQUITY","symbol":"SPY","realtime":{realtime},"quote":{{{fields}}}}}}}"#
            ),
        );
        web::webull_ticket::clear_quotes(&w.app);
        let (s, v) = w.preview(market(("qty", "1"))).await;
        assert_eq!(s, StatusCode::BAD_REQUEST, "{realtime}: {v}");
    }
    assert!(w.live_rows().is_empty());
}

#[tokio::test]
async fn a_limit_that_follows_the_quote_goes_by_the_newest_one() {
    let w = world();
    w.live_ready().await;
    w.spy_quote(50.0, 49.99, 50.01, 1);
    let mut follows = buy_limit("1", "50.01");
    follows["follows_quote"] = json!(true);
    let r = w.held(follows.clone()).await;
    assert_eq!(w.arm(&r).await.0, StatusCode::OK);
    let typed = w.held(buy_limit("1", "50.01")).await;
    assert_eq!(w.arm(&typed).await.0, StatusCode::OK);
    w.later(30);
    w.spy_quote(50.0, 49.99, 50.01, 0);
    let (s, v) = w.send(&r).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(w.places(&w.live), 1);
    let (s, v) = w.send(&typed).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(w.places(&w.live), 2);

    // An old quote of the server's own at the same price is held, and said to be old.
    w.later(20);
    let (s, v) = w.preview(follows).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let facts = v["facts"].to_string();
    assert!(facts.contains("This quote is "), "{facts}");
}

#[tokio::test]
async fn a_live_send_whose_read_fails_while_another_waits_never_promises_nothing_went() {
    let w = world();
    w.live_ready().await;
    w.spy_quote(50.0, 49.99, 50.01, 1);
    let r = w.held(buy_limit("1", "50")).await;
    assert_eq!(w.arm(&r).await.0, StatusCode::OK);
    let (entered_tx, entered) = tokio::sync::oneshot::channel();
    let (release, release_rx) = std::sync::mpsc::channel();
    *w.live_peek.pause.lock().unwrap() = Some(Pause {
        call: webull::Call::OpenOrders,
        entered: entered_tx,
        release: release_rx,
    });
    let (go, wait) = tokio::sync::oneshot::channel::<()>();
    let (first, second, ()) = tokio::join!(
        w.send(&r),
        async {
            wait.await.unwrap();
            w.send(&r).await
        },
        async {
            tokio::time::timeout(Duration::from_secs(10), entered)
                .await
                .expect("the first Send reads")
                .unwrap();
            go.send(()).unwrap();
            tokio::time::sleep(Duration::from_millis(200)).await;
            *w.live_peek.fail_once.lock().unwrap() = Some(webull::Call::Positions);
            let _ = release.send(());
        }
    );
    assert_ne!(first.0, StatusCode::OK, "{}", first.1);
    assert!(first.1.get("not_sent").is_none(), "{}", first.1);
    assert!(!err(&first.1).contains("Nothing was sent"), "{}", first.1);
    assert_eq!(second.0, StatusCode::OK, "{}", second.1);
    assert_eq!(second.1["status"], "sent", "{}", second.1);
    assert_eq!(w.places(&w.live), 1);
}

#[tokio::test]
async fn an_unclear_live_send_is_read_back_with_the_client_that_placed_it() {
    let w = world();
    w.live_ready().await;
    w.spy_quote(50.0, 49.99, 50.01, 1);
    w.live
        .next_place(webull::fake::NextPlace::KeptButLost("timed out".into()));
    let r = w.held(buy_limit("1", "50")).await;
    assert_eq!(w.arm(&r).await.0, StatusCode::OK);
    let other = Arc::new(Fake::sandbox());
    let ot: Arc<dyn webull::Transport> = other.clone();
    let make: web::webull_ticket::Maker =
        Arc::new(move |k| webull::Client::with_mode(webull::Mode::Live, k, ot.clone()));
    let (entered_tx, entered) = tokio::sync::oneshot::channel();
    let (release, release_rx) = std::sync::mpsc::channel();
    *w.live_peek.pause.lock().unwrap() = Some(Pause {
        call: webull::Call::Place,
        entered: entered_tx,
        release: release_rx,
    });
    let ((s, v), ()) = tokio::join!(w.send(&r), async {
        tokio::time::timeout(Duration::from_secs(10), entered)
            .await
            .expect("the Send places")
            .unwrap();
        w.app.webull.use_live_client(make);
        let _ = release.send(());
    });
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["status"], "sent", "{v}");
    assert_eq!(w.places(&w.live), 1);
    assert_eq!(
        other.sent.lock().unwrap().len(),
        0,
        "the new client is never asked"
    );
}

/// The body of the `n`th order placed at `f`.
fn placed(f: &Fake, n: usize) -> String {
    f.sent
        .lock()
        .unwrap()
        .iter()
        .filter(|s| s.method == "POST" && s.url.contains("/trading/orders/place"))
        .nth(n)
        .and_then(|s| s.body.clone())
        .unwrap_or_default()
}

fn follows(mut b: Value) -> Value {
    b["follows_quote"] = json!(true);
    b
}

fn sell_limit(size: (&str, &str), price: &str) -> Value {
    let mut b =
        json!({"symbol": "SPY", "side": "sell", "order_type": "limit", "limit_price": price});
    b[size.0] = json!(size.1);
    b
}

#[tokio::test]
async fn a_following_limit_or_page_price_unlike_the_servers_quote_is_previewed_again() {
    let w = world();
    w.live_ready().await;
    w.live.set_cash(webull::fake::CASH_ACCOUNT, 1000.0);
    w.spy_quote(50.0, 50.20, 50.25, 1);
    // The page followed an older ask: refused, never repriced.
    let (s, v) = w.preview(follows(buy_limit("1", "50.01"))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{v}");
    assert!(err(&v).contains("preview again"), "{v}");
    assert!(w.live_rows().is_empty());
    // A page that sized from another price: refused the same way.
    let mut b = market(("qty", "1"));
    b["quote_price"] = json!("50.01");
    let (s, v) = w.preview(b.clone()).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{v}");
    assert!(err(&v).contains("preview again"), "{v}");
    assert!(w.live_rows().is_empty());
    // The server's own ask: held, its source and time kept with the hold.
    b["quote_price"] = json!("50.25");
    let r = w.held(b).await;
    let row = &w.live_rows()[0];
    assert_eq!(row["preview_ref"], r.as_str());
    assert!(row["quote_at_ms"].as_i64().is_some(), "{row:?}");
    assert!(
        row["quote_src"].as_str().is_some_and(|s| !s.is_empty()),
        "{row:?}"
    );
    let r = w.held(follows(buy_limit("1", "50.25"))).await;
    assert!(w.live_rows().iter().any(|x| x["preview_ref"] == r.as_str()));
    // A typed limit is the limit typed, whatever the quote.
    let r = w.held(buy_limit("1", "50.01")).await;
    let row = w
        .live_rows()
        .into_iter()
        .find(|x| x["preview_ref"] == r.as_str())
        .unwrap();
    assert!(row["quote_at_ms"].is_null(), "{row:?}");
    let (s, v) = w.confirm_send(&r).await;
    assert_eq!(s, StatusCode::OK, "{v}");
}

#[tokio::test]
async fn a_quote_time_kept_with_the_hold_outlives_a_restart_and_a_lost_one_is_refused() {
    let mut w = world();
    w.live_ready().await;
    w.live.set_cash(webull::fake::CASH_ACCOUNT, 1000.0);
    w.spy_quote(50.0, 49.99, 50.01, 1);
    let r = w.held(market(("qty", "1"))).await;
    let lost = w.held(market(("qty", "1"))).await;
    w.restart();
    w.later(60);
    w.spy_quote(50.0, 49.99, 50.01, 0);
    let (s, v) = w.confirm_send(&r).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(w.places(&w.live), 1);

    // With no quote at all at Send time, a market BUY is refused, never sent unpriced.
    w.schwab.answer(schwab::QUOTES_PATH, 500, "{}");
    web::webull_ticket::clear_quotes(&w.app);
    let (s, v) = w.confirm_send(&lost).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{v}");
    assert_eq!(w.places(&w.live), 1);
}

#[tokio::test]
async fn a_following_sale_goes_at_the_limit_confirmed_however_old_the_bid() {
    for bid in [true, false] {
        let w = world();
        w.live_ready().await;
        w.live.hold(webull::fake::CASH_ACCOUNT, "SPY", 6.0, 50.0);
        if bid {
            w.spy_quote(50.0, 49.99, 50.01, 30);
        } else {
            let t = w.now().timestamp_millis();
            w.schwab.answer(
                schwab::QUOTES_PATH,
                200,
                &format!(
                    r#"{{"SPY":{{"assetMainType":"EQUITY","symbol":"SPY","realtime":true,"quote":{{"lastPrice":50.0,"askPrice":50.01,"quoteTime":{t},"tradeTime":{t}}}}}}}"#
                ),
            );
            web::webull_ticket::clear_quotes(&w.app);
        }
        let r = w.held(follows(sell_limit(("qty", "2"), "50"))).await;
        assert_eq!(w.arm(&r).await.0, StatusCode::OK);
        w.later(16);
        let (s, v) = w.send(&r).await;
        assert_eq!(s, StatusCode::OK, "{bid}: {v}");
        assert_eq!(v["status"], "sent", "{v}");
        let body = placed(&w.live, 0);
        assert!(body.contains("\"limit_price\":\"50"), "{body}");

        // Half of what is left, rounded to what Webull takes: an exit at the limit confirmed.
        let r = w.held(sell_limit(("percent", "50"), "50")).await;
        assert_eq!(w.arm(&r).await.0, StatusCode::OK);
        w.later(16);
        let (s, v) = w.send(&r).await;
        assert_eq!(s, StatusCode::OK, "{bid}: {v}");
        assert_eq!(w.places(&w.live), 2);
        let body = placed(&w.live, 1);
        assert!(body.contains("\"limit_price\":\"50"), "{body}");
    }
}

#[tokio::test]
async fn a_sale_needs_no_fresh_account_list_and_a_buy_still_does() {
    let w = world();
    w.live_ready().await;
    w.live.set_cash(webull::fake::CASH_ACCOUNT, 1000.0);
    w.live.hold(webull::fake::CASH_ACCOUNT, "SPY", 3.0, 50.0);
    w.spy_quote(50.0, 49.99, 50.01, 1);
    let sale = w.held(sell_limit(("qty", "1"), "50")).await;
    let buy = w.held(buy_limit("1", "50")).await;
    w.later(61);
    w.live.lose(webull::Call::Accounts, "timed out");
    let (s, v) = w.confirm_send(&sale).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["status"], "sent", "{v}");
    let (s, v) = w.confirm_send(&buy).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{v}");
    assert!(v.get("not_sent").is_none(), "{v}");
    assert_eq!(w.places(&w.live), 1);
}

#[tokio::test]
async fn a_percent_buy_made_whole_keeps_its_quotes_time_to_the_send() {
    let w = world();
    w.live_ready().await;
    w.live.set_cash(webull::fake::CASH_ACCOUNT, 1000.0);
    let pct = || {
        follows(
            json!({"symbol": "SPY", "side": "buy", "order_type": "limit",
            "percent": "20", "limit_price": "50.01", "stop_price": "49.50"}),
        )
    };
    w.spy_quote(50.0, 49.99, 50.01, 4);
    let quoted = (w.now() - secs(4)).timestamp_millis();
    let old = w.held(pct()).await;
    let row = |r: &str| {
        w.live_rows()
            .into_iter()
            .find(|x| x["preview_ref"] == r)
            .unwrap()
    };
    assert_eq!(row(&old)["qty"], "3", "{:?}", row(&old));
    assert_eq!(row(&old)["quote_at_ms"], quoted, "{:?}", row(&old));
    // A fixed whole-share LIMIT buy made from percent remains sendable after >15s.
    w.later(60);
    w.spy_quote(50.0, 49.99, 50.01, 0);
    let (s, v) = w.confirm_send(&old).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(w.places(&w.live), 1);
    assert_eq!(row(&old)["qty"], "3", "{:?}", row(&old));
    let r = w.held(pct()).await;
    w.later(5);
    let (s, v) = w.confirm_send(&r).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(w.places(&w.live), 2);
    assert_eq!(row(&r)["qty"], "3", "{:?}", row(&r));
}

#[tokio::test]
async fn a_quote_that_grows_old_as_a_send_reads_it_is_no_refusal() {
    let w = world();
    w.live_ready().await;
    w.live.set_cash(webull::fake::CASH_ACCOUNT, 1000.0);
    w.spy_quote(50.0, 49.99, 50.01, 1);
    let r = w.held(market(("qty", "1"))).await;
    assert_eq!(w.arm(&r).await.0, StatusCode::OK);
    let o = w.offset.clone();
    w.later(5);
    w.spy_quote(50.0, 49.99, 50.01, 14);
    w.schwab.meanwhile("GET", schwab::QUOTES_PATH, move || {
        o.fetch_add(2, Ordering::SeqCst);
    });
    let (s, v) = w.send(&r).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(w.places(&w.live), 1);
}

#[tokio::test]
async fn a_switch_read_off_inside_a_live_send_says_its_preview_is_still_held() {
    let w = world();
    w.live_ready().await;
    w.live.set_cash(webull::fake::CASH_ACCOUNT, 1000.0);
    w.spy_quote(50.0, 49.99, 50.01, 1);
    let r = w.held(market(("qty", "1"))).await;
    assert_eq!(w.arm(&r).await.0, StatusCode::OK);
    let book = store::webull::Book::Live;
    let genuine = w.store.wpaper_trading(book).unwrap().unwrap();
    let st = w.store.clone();
    // The Send's own quote read, before its checks make a client: the switch reads off there.
    w.spy_quote(50.0, 49.99, 50.01, 1);
    w.schwab.meanwhile("GET", schwab::QUOTES_PATH, move || {
        st.set_wpaper_trading(book, true, "a script", "2026-12-04T15:00:00.000Z", "forged")
            .unwrap();
    });
    let (s, v) = w.send(&r).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{v}");
    assert_eq!(v["still_held"], true, "{v}");
    assert!(v.get("not_sent").is_none(), "{v}");
    assert!(!err(&v).to_lowercase().contains("nothing was sent"), "{v}");
    assert!(err(&v).contains("still held"), "{v}");
    w.store
        .set_wpaper_trading(book, genuine.0, &genuine.1, &genuine.2, &genuine.3)
        .unwrap();
    let (s, v) = w.confirm_send(&r).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(w.places(&w.live), 1);

    // An unarmed Send keeps its Preview, and says so.
    let r = w.held(buy_limit("1", "50")).await;
    let (s, v) = w.send(&r).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{v}");
    assert_eq!(v["still_held"], true, "{v}");
    assert!(v.get("not_sent").is_none(), "{v}");
}

fn sale(size: (&str, &str)) -> Value {
    let mut b = json!({"symbol": "SPY", "side": "sell", "order_type": "market"});
    b[size.0] = json!(size.1);
    b
}

#[tokio::test]
async fn a_live_fraction_goes_on_an_old_quote_and_keeps_its_fraction() {
    let w = world();
    w.live_ready().await;
    w.live.set_cash(webull::fake::CASH_ACCOUNT, 1000.0);
    w.live.hold(webull::fake::CASH_ACCOUNT, "SPY", 3.0, 50.0);
    w.spy_quote(50.0, 49.99, 50.01, 1);
    let r = w.held(sale(("qty", "0.5"))).await;
    assert_eq!(w.arm(&r).await.0, StatusCode::OK);
    w.later(16);
    let (s, v) = w.send(&r).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let body = placed(&w.live, 0);
    assert!(body.contains(r#""quantity":"0.5""#), "{body}");
    // Previewed on a bid 16 seconds old.
    w.spy_quote(50.0, 49.99, 50.01, 16);
    let r = w.held(sale(("qty", "0.5"))).await;
    let (s, v) = w.confirm_send(&r).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert!(placed(&w.live, 1).contains(r#""quantity":"0.5""#));
    // So does a buy, told how old its price is.
    let r = w.held(market(("qty", "0.5"))).await;
    let (s, v) = w.confirm_send(&r).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(w.places(&w.live), 3);
}

#[tokio::test]
async fn a_live_cap_that_cannot_be_read_stops_only_openings() {
    let w = world();
    w.live_ready().await;
    w.live.set_cash(webull::fake::CASH_ACCOUNT, 1000.0);
    w.live.hold(webull::fake::CASH_ACCOUNT, "SPY", 3.0, 50.0);
    w.spy_quote(50.0, 49.99, 50.01, 1);
    let r = w.held(sell_limit(("qty", "1"), "50")).await;
    assert_eq!(w.arm(&r).await.0, StatusCode::OK);
    w.store.wlive_break_cap_for_tests().unwrap();
    // At the Send's take.
    let (s, v) = w.send(&r).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    // At a Preview.
    let (s, v) = w.preview(sell_limit(("qty", "1"), "50")).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert!(v["cap"].is_number(), "{v}");
    let (s, v) = w.preview(buy_limit("1", "50")).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{v}");
    assert_eq!(w.places(&w.live), 1);
}

#[tokio::test]
async fn a_live_extended_hours_order_goes_on_an_old_quote() {
    let w = world();
    w.live_ready().await;
    w.live.hold(webull::fake::CASH_ACCOUNT, "SPY", 3.0, 50.0);
    w.later(7 * 3600);
    w.spy_quote(50.0, 49.99, 50.01, 61);
    let mut b = sell_limit(("qty", "2"), "50.00");
    b["session"] = json!("extended");
    let r = w.held(b).await;
    let (s, v) = w.confirm_send(&r).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let mut far = sell_limit(("qty", "1"), "40.00");
    far["session"] = json!("extended");
    let (s, v) = w.preview(far).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let facts = v["facts"].to_string();
    assert!(
        facts.contains("40.00 is 20% below the newest price, 50.00"),
        "{v}"
    );
    let (s, v) = w.preview(in_session("extended", "1", "50.00")).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert!(
        v["facts"]
            .to_string()
            .contains("The newest price, 50.00, is"),
        "{v}"
    );
    assert_eq!(w.places(&w.live), 1);
}

#[tokio::test]
async fn a_live_sale_partly_filled_and_then_off_the_list_holds_what_is_left() {
    let w = world();
    w.live_ready().await;
    w.live.hold(webull::fake::CASH_ACCOUNT, "SPY", 10.0, 50.0);
    w.spy_quote(50.0, 49.99, 50.01, 1);
    let r = w.held(sell_limit(("qty", "6"), "60")).await;
    assert_eq!(w.confirm_send(&r).await.0, StatusCode::OK);
    let cid = w.cid(&r);
    w.live.fill(&cid, 2.0, 60.0).unwrap();
    w.later(11);
    w.get("/api/webull/live/ticket").await;
    // Off the open list, and its own lookup fails.
    w.live.move_to(&cid, "PENDING").unwrap();
    w.live.lose(webull::Call::Order, "connection reset");
    w.later(11);
    w.get("/api/webull/live/ticket").await;
    w.spy_quote(50.0, 49.99, 50.01, 1);
    let (s, v) = w.preview(sell_limit(("qty", "5"), "50")).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{v}");
    assert!(err(&v).contains("free to sell"), "{v}");
    let (s, v) = w.preview(sell_limit(("qty", "4"), "50")).await;
    assert_eq!(s, StatusCode::OK, "{v}");
}

#[tokio::test]
async fn a_live_stock_order_never_goes_to_the_crypto_account_and_without_cash_takes_margin() {
    let w = world();
    w.live.add_crypto_account("SBXACRYPTO1", 1_000.0);
    w.live_ready().await;
    w.spy_quote(50.0, 49.99, 50.01, 1);
    let r = w.held(buy_limit("1", "50")).await;
    assert_eq!(w.live_row(&r)["account_id"], webull::fake::CASH_ACCOUNT);

    let mut b = buy_limit("1", "50");
    b["account_id"] = json!("SBXACRYPTO1");
    let (s, v) = w.preview(b).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{v}");
    assert!(err(&v).contains("crypto account"), "{v}");

    let c = json!({"symbol": "BTCUSD", "side": "buy", "order_type": "market",
        "qty": "0.001", "asset": "crypto"});
    let (s, v) = w.preview(c).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{v}");

    w.live.drop_account(webull::fake::CASH_ACCOUNT);
    w.later(61);
    w.spy_quote(50.0, 49.99, 50.01, 1);
    let rd = w.held(buy_limit("1", "50")).await;
    assert_eq!(
        w.live_row(&rd)["account_id"],
        webull::fake::MARGIN_ACCOUNT,
        "with no CASH account the first stock account, never the crypto one"
    );
    let mut m = buy_limit("1", "50");
    m["account_id"] = json!(webull::fake::MARGIN_ACCOUNT);
    let rm = w.held(m).await;
    assert_eq!(
        w.live_row(&rm)["account_id"],
        webull::fake::MARGIN_ACCOUNT,
        "a named stock account still goes"
    );
    assert_eq!(w.places(&w.live), 0);
    assert_eq!(w.places(&w.fake), 0);
}

#[tokio::test]
async fn a_fresh_live_view_without_cash_names_the_first_stock_account_and_its_exit_goes_there() {
    use webull::fake::MARGIN_ACCOUNT;
    const CRYPTO: &str = "SBXACRYPTO1";
    // (accounts kept, the account the fresh view names)
    let layouts: [(&[&str], Option<&str>); 4] = [
        (&[MARGIN_ACCOUNT], Some(MARGIN_ACCOUNT)),
        (&[MARGIN_ACCOUNT, CRYPTO], Some(MARGIN_ACCOUNT)),
        (&[CASH_ACCOUNT, CRYPTO], Some(CASH_ACCOUNT)),
        (&[CRYPTO], None),
    ];
    for (kept, named) in layouts {
        let w = world();
        w.live.add_crypto_account(CRYPTO, 1_000.0);
        for a in [CASH_ACCOUNT, MARGIN_ACCOUNT, CRYPTO] {
            if !kept.contains(&a) {
                w.live.drop_account(a);
            }
        }
        w.live.hold(CRYPTO, "SPY", 3.0, 50.0);
        if let Some(n) = named {
            w.live.hold(n, "SPY", 3.0, 50.0);
        }
        w.live_ready().await;
        w.spy_quote(50.0, 49.99, 50.01, 1);
        let (s, v) = w.get("/api/webull/live/ticket").await;
        assert_eq!(s, StatusCode::OK, "{kept:?}: {v}");
        if kept.contains(&CRYPTO) {
            let mut c = sell_limit(("qty", "1"), "50");
            c["account_id"] = json!(CRYPTO);
            let (s, cv) = w.preview(c).await;
            assert_eq!(s, StatusCode::BAD_REQUEST, "{kept:?}: {cv}");
            assert!(err(&cv).contains("crypto account"), "{kept:?}: {cv}");
        }
        let Some(n) = named else {
            assert!(v["account"]["account_id"].is_null(), "{v}");
            let (s, v) = w.preview(sell_limit(("qty", "1"), "50")).await;
            assert_eq!(s, StatusCode::BAD_REQUEST, "{v}");
            assert!(err(&v).contains("only the crypto account"), "{v}");
            assert_eq!(w.places(&w.live), 0);
            continue;
        };
        assert_eq!(v["account"]["account_id"], n, "{kept:?}: {v}");
        let unnamed = w.held(sell_limit(("qty", "1"), "50")).await;
        assert_eq!(w.live_row(&unnamed)["account_id"], n, "{kept:?}");
        let mut sale = sell_limit(("qty", "1"), "50");
        sale["account_id"] = v["account"]["account_id"].clone();
        let r = w.held(sale).await;
        assert_eq!(w.live_row(&r)["account_id"], n);
        let (s, v) = w.confirm_send(&r).await;
        assert_eq!(s, StatusCode::OK, "{kept:?}: {v}");
        assert_eq!(v["status"], "sent", "{v}");
        assert_eq!(w.places(&w.live), 1);
        let body = w
            .live
            .sent
            .lock()
            .unwrap()
            .iter()
            .find(|x| x.method == "POST" && x.url.contains("/trading/orders/place"))
            .and_then(|x| x.body.clone())
            .unwrap();
        let body: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(body["account_id"], n, "{kept:?}: {body}");
        assert_eq!(w.places(&w.fake), 0);
    }
}

const COIN_ACCT: &str = "SBXACRYPTO1";

impl World {
    /// BTCUSD at Webull, now (`age` seconds old).
    fn coin_quote(&self, bid: f64, ask: f64, age: i64) {
        let t = (self.now() - secs(age)).timestamp_millis();
        self.live.quote("BTCUSD", (bid + ask) / 2.0, bid, ask, t);
    }

    /// Live on, the crypto account and BTCUSD listed, the live crypto switch on, a tight quote.
    async fn coin_ready(&self) {
        self.live.add_crypto_account(COIN_ACCT, 1_000.0);
        self.live.coin("BTCUSD", "OC", "0.01", "1");
        self.live_ready().await;
        let (s, v) = self.crypto_on(true).await;
        assert_eq!(s, StatusCode::OK, "{v}");
        self.coin_quote(49_990.0, 50_010.0, 1);
    }

    async fn crypto_on(&self, on: bool) -> (StatusCode, Value) {
        self.post(
            "/api/crypto/trading",
            json!({"ticket": "webull", "live": true, "on": on, "confirm": true, "password": PASSWORD}),
        )
        .await
    }
}

fn coin(side: &str, kind: &str, size: (&str, &str)) -> Value {
    let mut b = json!({"symbol": "BTCUSD", "side": side, "order_type": kind, "asset": "crypto"});
    b[size.0] = json!(size.1);
    if kind == "limit" {
        b["limit_price"] = json!("50000");
    }
    // The ticket guard's stop, as on any BUY.
    if side == "buy" {
        b["stop_price"] = json!("49000");
    }
    b
}

// Order rules A2, A3, B1, B3: a live coin goes to the crypto account only, with its own switch.
#[tokio::test]
async fn a_live_coin_goes_to_the_crypto_account_only_with_its_switch() {
    let w = world();
    w.live.add_crypto_account(COIN_ACCT, 1_000.0);
    w.live.coin("BTCUSD", "OC", "0.01", "1");
    w.live_ready().await;
    w.coin_quote(49_990.0, 50_010.0, 1);
    let b = coin("buy", "limit", ("qty", "0.001"));
    let (s, v) = w.preview(b.clone()).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "switch off: {v}");
    let (s, v) = w.crypto_on(true).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let mut named = b.clone();
    named["account_id"] = json!(webull::fake::CASH_ACCOUNT);
    let (s, v) = w.preview(named).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "a stock account: {v}");
    assert!(err(&v).contains("not the crypto account"), "{v}");
    let (s, v) = w.preview(b).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["account_id"], COIN_ACCT, "{v}");
    assert_eq!(v["terms"]["asset"], "crypto", "{v}");
    assert!(v["words"].as_str().unwrap().contains("DAY CRYPTO"), "{v}");
    let r = v["ref"].as_str().unwrap().to_string();
    let (s, v) = w.confirm_send(&r).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["status"], "sent", "{v}");
    let body = placed(&w.live, 0);
    assert!(
        body.contains(COIN_ACCT) && body.contains("CRYPTO"),
        "{body}"
    );
    assert_eq!(w.places(&w.live), 1);
    assert_eq!(w.places(&w.fake), 0, "never the sandbox");
}

// Order rule A1: dollars become coins at the Preview and the Send sends exactly those coins.
#[tokio::test]
async fn live_coins_sized_from_dollars_are_fixed_at_the_preview() {
    let w = world();
    w.coin_ready().await;
    let mut b = coin("buy", "market", ("notional", "10"));
    b["stop_price"] = json!("20000");
    let (s, v) = w.preview(b).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["terms"]["qty"], "0.00019996", "{v}");
    assert!(v["terms"]["notional"].is_null(), "{v}");
    let r = v["ref"].as_str().unwrap().to_string();
    w.coin_quote(24_990.0, 25_010.0, 1);
    let (_, v) = w.confirm_send(&r).await;
    assert_eq!(v["status"], "sent", "{v}");
    let body = placed(&w.live, 0);
    assert!(
        body.contains("0.00019996") && body.contains("IOC"),
        "{body}"
    );
}

// Order rule A2: the crypto account's class is read again at the Send.
#[tokio::test]
async fn a_live_coin_send_reads_the_crypto_account_again() {
    let w = world();
    w.coin_ready().await;
    let r = w.held(coin("buy", "limit", ("qty", "0.001"))).await;
    w.live.drop_account(COIN_ACCT);
    let (_, v) = w.confirm_send(&r).await;
    assert_ne!(v["status"], "sent", "{v}");
    assert_eq!(w.places(&w.live), 0);
}

// Order rule A5: a sale of coins held goes; a MARKET buy goes too, told of a wide or an old quote.
#[tokio::test]
async fn a_live_market_coin_buy_is_told_of_a_wide_or_an_old_quote_and_goes() {
    let w = world();
    w.coin_ready().await;
    w.live.hold(COIN_ACCT, "BTCUSD", 0.01, 40_000.0);
    w.coin_quote(45_000.0, 50_000.0, 1);
    let (s, v) = w.preview(coin("buy", "market", ("qty", "0.001"))).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let facts = v["facts"].to_string();
    assert!(facts.contains("Spread 10.53%"), "{facts}");
    assert!(facts.contains("wide, a limit"), "{facts}");
    let (_, v) = w.confirm_send(v["ref"].as_str().unwrap()).await;
    assert_eq!(v["status"], "sent", "{v}");
    let r = w.held(coin("sell", "market", ("qty", "0.001"))).await;
    let (_, v) = w.confirm_send(&r).await;
    assert_eq!(v["status"], "sent", "{v}");
    w.coin_quote(49_990.0, 50_010.0, 20);
    let (s, v) = w.preview(coin("buy", "market", ("qty", "0.001"))).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let facts = v["facts"].to_string();
    assert!(facts.contains("This quote is 20 seconds old"), "{facts}");
    let (_, v) = w.confirm_send(v["ref"].as_str().unwrap()).await;
    assert_eq!(v["status"], "sent", "{v}");
    assert_eq!(w.places(&w.live), 3);
}

// Order rule A6: coins not held are never sold.
#[tokio::test]
async fn a_live_coin_not_held_is_never_sold_short() {
    let w = world();
    w.coin_ready().await;
    let (s, v) = w.preview(coin("sell", "limit", ("qty", "0.001"))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{v}");
    assert_eq!(w.places(&w.live), 0);
}

// Walls: live coins never reach the held rows or the me book.
#[tokio::test]
async fn live_coins_never_reach_the_held_rows_or_the_me_book() {
    let w = world();
    w.coin_ready().await;
    w.live.hold(COIN_ACCT, "BTCUSD", 0.01, 40_000.0);
    w.live.hold(webull::fake::CASH_ACCOUNT, "SPY", 2.0, 50.0);
    w.get("/api/webull/live/ticket").await;
    let h = w.app.held_rows();
    assert!(
        h.positions.iter().all(|p| !p.symbol.contains("BTC")),
        "{:?}",
        h.positions
    );
    for t in ["orders", "fills"] {
        let n = w
            .store
            .query_json(&format!("SELECT * FROM {t}"), &[])
            .unwrap()
            .len();
        assert_eq!(n, 0, "{t}");
    }
}

fn ref_of(v: &Value) -> String {
    v["ref"].as_str().unwrap_or_default().to_string()
}

// Order rules A5 and B1's crypto note: with the crypto switch off, never set or not signed, a
// live sale of coins held still goes and a buy does not; the ticket's own switch still stops both.
#[tokio::test]
async fn a_live_coin_sale_goes_with_the_crypto_switch_off_and_a_buy_does_not() {
    let w = world();
    w.coin_ready().await;
    w.live.hold(COIN_ACCT, "BTCUSD", 0.01, 40_000.0);
    let buy = coin("buy", "limit", ("qty", "0.001"));
    let sale = coin("sell", "limit", ("qty", "0.001"));
    let b = w.held(buy.clone()).await;
    let x = w.held(sale.clone()).await;
    let (s, v) = w.crypto_on(false).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let (s, v) = w.arm(&b).await;
    assert_ne!(s, StatusCode::OK, "a buy armed with the switch off: {v}");
    assert!(err(&v).contains("crypto"), "{v}");
    assert_ne!(w.send(&b).await.1["status"], "sent");
    let (s, v) = w.confirm_send(&x).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["status"], "sent", "{v}");
    assert!(placed(&w.live, 0).contains(COIN_ACCT));
    let (s, v) = w.preview(buy.clone()).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{v}");
    assert!(err(&v).contains("crypto"), "{v}");
    let r = w.held(sale.clone()).await;
    assert_eq!(w.confirm_send(&r).await.1["status"], "sent");
    w.store
        .set_crypto_trading(
            store::crypto::CryptoTicket::Webull,
            true,
            true,
            "screen",
            "2026-12-04T15:00:00.000Z",
            "not signed",
        )
        .unwrap();
    let (s, v) = w.preview(buy).await;
    assert_eq!(
        s,
        StatusCode::BAD_REQUEST,
        "a row not signed reads off: {v}"
    );
    let r = w.held(sale.clone()).await;
    assert_eq!(w.confirm_send(&r).await.1["status"], "sent");
    let (s, v) = w.preview(coin("sell", "limit", ("qty", "1"))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "over what is held: {v}");
    let r = w.held(sale).await;
    assert_eq!(w.arm(&r).await.0, StatusCode::OK);
    let (s, v) = w.live_on(false).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_ne!(w.send(&r).await.1["status"], "sent");
    assert_eq!(w.places(&w.live), 3, "the ticket's switch stops a sale");
    assert_eq!(w.places(&w.fake), 0);
}

// Order rule A5: a live sale of a count of coins needs no quote, and its Send asks for no quote,
// no second read of the coin's details and, with the account list unread, goes on the crypto
// account its Preview named; a buy does not go on that.
#[tokio::test]
async fn a_live_coin_sale_needs_no_quote_coin_read_or_account_list_at_the_send() {
    let w = world();
    w.coin_ready().await;
    w.live.hold(COIN_ACCT, "BTCUSD", 0.01, 40_000.0);
    w.live.lose(webull::Call::CryptoSnapshots, "timed out");
    let (s, v) = w.preview(coin("sell", "market", ("qty", "0.001"))).await;
    assert_eq!(s, StatusCode::OK, "no quote at all: {v}");
    let x = ref_of(&v);
    let b = w.held(coin("buy", "limit", ("qty", "0.001"))).await;
    w.live.lose(webull::Call::CryptoCoins, "timed out");
    w.live.lose(webull::Call::Accounts, "timed out");
    w.later(61);
    let (s, v) = w.confirm_send(&x).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["status"], "sent", "{v}");
    let body = placed(&w.live, 0);
    assert!(
        body.contains(COIN_ACCT) && body.contains("MARKET") && body.contains("0.001"),
        "{body}"
    );
    let (_, v) = w.confirm_send(&b).await;
    assert_ne!(v["status"], "sent", "a buy needs the account read: {v}");
    assert_eq!(w.places(&w.live), 1);
}

// Order rule A2: the coin form's view names the crypto account alone, whatever the
// stock accounts read; a key with only a crypto account still previews and sells coins.
#[tokio::test]
async fn the_coin_view_names_the_crypto_account_and_a_crypto_only_key_still_sells() {
    let w = world();
    w.coin_ready().await;
    w.live.hold(COIN_ACCT, "BTCUSD", 0.01, 40_000.0);
    let (s, v) = w.get("/api/webull/live/ticket?asset=crypto").await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["crypto_account"]["account_id"], COIN_ACCT, "{v}");
    assert!(
        v["accounts"]
            .as_array()
            .unwrap()
            .iter()
            .all(|a| a["account_id"] != COIN_ACCT),
        "{v}"
    );
    let (_, v) = w.get("/api/webull/live/ticket").await;
    assert!(
        v["crypto_account"].is_null(),
        "a stock view names none: {v}"
    );
    w.live.drop_account(webull::fake::CASH_ACCOUNT);
    w.live.drop_account(webull::fake::MARGIN_ACCOUNT);
    w.later(61);
    let (_, v) = w.get("/api/webull/live/ticket?asset=crypto").await;
    assert_eq!(v["crypto_account"]["account_id"], COIN_ACCT, "{v}");
    assert!(v["account"].is_null(), "no stock account: {v}");
    let r = w.held(coin("sell", "limit", ("qty", "0.001"))).await;
    assert_eq!(w.confirm_send(&r).await.1["status"], "sent");
    assert!(placed(&w.live, 0).contains(COIN_ACCT));
}

// Order rules A1, A5: a live sale's least is the coin's own ($1 here, not $2), and it keeps the price its Preview checked: a bid that falls before the Send neither
// re-prices it nor refuses it.
#[tokio::test]
async fn a_live_coin_sale_s_least_is_the_coin_s_own_and_keeps_its_preview_s_price() {
    let w = world();
    w.coin_ready().await;
    w.live.hold(COIN_ACCT, "BTCUSD", 0.01, 40_000.0);
    let (s, v) = w.preview(coin("sell", "limit", ("qty", "0.00003"))).await;
    assert_eq!(s, StatusCode::OK, "$1.50 over the coin's own $1: {v}");
    // The program sends it; what Webull's own least is stays Webull's answer (the fake's is $2).
    w.confirm_send(&ref_of(&v)).await;
    assert!(
        placed(&w.live, 0).contains("0.00003"),
        "{}",
        placed(&w.live, 0)
    );
    let (s, v) = w.preview(coin("sell", "market", ("qty", "0.0001"))).await;
    assert_eq!(s, StatusCode::OK, "about $5 at the bid: {v}");
    let r = ref_of(&v);
    w.coin_quote(30_000.0, 30_020.0, 1);
    let quotes = || {
        w.live
            .sent
            .lock()
            .unwrap()
            .iter()
            .filter(|s| s.url.contains("/market-data/crypto/snapshots"))
            .count()
    };
    let asked = quotes();
    let (_, v) = w.confirm_send(&r).await;
    assert_eq!(v["status"], "sent", "{v}");
    assert_eq!(quotes(), asked, "the Send reads no quote");
    assert!(
        placed(&w.live, 1).contains("0.0001"),
        "{}",
        placed(&w.live, 1)
    );
    let (s, v) = w.preview(coin("buy", "limit", ("qty", "0.00003"))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "a $1.50 buy: {v}");
    assert!(err(&v).contains("2.00"), "{v}");
}

impl World {
    fn coin_snapshots(&self) -> usize {
        self.live
            .sent
            .lock()
            .unwrap()
            .iter()
            .filter(|s| s.url.contains("/market-data/crypto/snapshots"))
            .count()
    }

    fn coin_profiles(&self) -> usize {
        self.live
            .sent
            .lock()
            .unwrap()
            .iter()
            .filter(|s| s.url.contains("/trading/instruments/crypto/profiles/list"))
            .count()
    }
}

// Order rule A5: a live coin sale by count or by a percent of the coins free reads no bid from
// its Preview through its Send: a bid that puts it under the coin's least or over its most
// refuses nothing here, and Webull's own book decides.
#[tokio::test]
async fn a_live_coin_sale_by_count_or_percent_reads_no_bid_from_preview_through_send() {
    let w = world();
    w.coin_ready().await;
    w.live.coin("BTCUSD", "OC", "0.01", "2");
    w.live
        .coin_sizes("BTCUSD", "0.00001", "0.00001", "10", "1000");
    w.live.hold(COIN_ACCT, "BTCUSD", 0.03, 40_000.0);
    w.coin_quote(49_990.0, 50_010.0, 1);
    let asked = w.coin_snapshots();
    let (s, v) = w.preview(coin("sell", "market", ("qty", "0.00004"))).await;
    assert_eq!(
        s,
        StatusCode::OK,
        "$1.9996 at the bid, the coin's least $2: {v}"
    );
    let small = ref_of(&v);
    w.coin_quote(50_010.0, 50_030.0, 1);
    let (s, v) = w.preview(coin("sell", "market", ("qty", "0.02"))).await;
    assert_eq!(
        s,
        StatusCode::OK,
        "$1,000.20 at the bid, the coin's most $1,000: {v}"
    );
    let big = ref_of(&v);
    let (s, v) = w.preview(coin("sell", "market", ("percent", "50"))).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let half = ref_of(&v);
    assert_eq!(w.confirm_send(&small).await.1["status"], "sent");
    w.coin_quote(49_990.0, 50_010.0, 1);
    assert_eq!(w.confirm_send(&big).await.1["status"], "sent");
    // The ticket's view reads the filled sales back (it names no coin, so asks no quote).
    w.later(11);
    w.get("/api/webull/live/ticket?asset=crypto").await;
    let (_, v) = w.confirm_send(&half).await;
    assert_eq!(v["status"], "sent", "{v}");
    assert_eq!(w.coin_snapshots(), asked, "no bid read");
    assert!(
        placed(&w.live, 2).contains("0.00498"),
        "{}",
        placed(&w.live, 2)
    );
    assert_eq!(w.places(&w.live), 3);
}

// Order rules A5, C3: a third live coin sale confirmed while two earlier sales were held goes
// with no view between the Sends: the earlier sales Webull's open list no longer shows are read
// back by their client_order_id before anything is refused, and their fills are not counted twice.
#[tokio::test]
async fn a_live_coin_sale_goes_before_any_view_learns_an_earlier_sale_s_fill() {
    let w = world();
    w.coin_ready().await;
    w.live.coin("BTCUSD", "OC", "0.01", "2");
    w.live
        .coin_sizes("BTCUSD", "0.00001", "0.00001", "10", "1000");
    w.live.hold(COIN_ACCT, "BTCUSD", 0.03, 40_000.0);
    w.coin_quote(50_010.0, 50_030.0, 1);
    let asked = w.coin_snapshots();
    let small = w.held(coin("sell", "market", ("qty", "0.00004"))).await;
    let big = w.held(coin("sell", "market", ("qty", "0.02"))).await;
    let half = w.held(coin("sell", "market", ("percent", "50"))).await;
    assert_eq!(w.confirm_send(&small).await.1["status"], "sent");
    // Webull's book: $2.0004 for the small sale, $999.80 for the big one.
    w.coin_quote(49_990.0, 50_010.0, 1);
    assert_eq!(w.confirm_send(&big).await.1["status"], "sent");
    let reads = w.order_reads();
    let (_, v) = w.confirm_send(&half).await;
    assert_eq!(v["status"], "sent", "{v}");
    assert_eq!(w.order_reads(), reads + 2, "both earlier sales read back");
    assert!(
        placed(&w.live, 2).contains("0.00498"),
        "{}",
        placed(&w.live, 2)
    );
    assert_eq!(w.places(&w.live), 3);
    assert_eq!(w.coin_snapshots(), asked, "no bid read");
}

// Order rules A5, C3: before a live coin sale is refused as over what is free, an earlier sale
// missing from Webull's open list is read back. Still working, it keeps the coins it holds and
// the sale is refused; its read failing, the Send stops unspent and nothing is taken from its
// absence; read again as filled, the same Send goes.
#[tokio::test]
async fn a_live_coin_sale_over_what_is_free_reads_an_earlier_sale_back_and_infers_nothing() {
    let w = world();
    w.coin_ready().await;
    w.live.hold(COIN_ACCT, "BTCUSD", 0.01, 40_000.0);
    let first = w.held(coin("sell", "limit", ("qty", "0.006"))).await;
    assert_eq!(w.confirm_send(&first).await.1["status"], "sent");
    let cid = w.cid(&first);
    // Off Webull's open list and still working.
    w.live.move_to(&cid, "PENDING").unwrap();
    w.live.hold(COIN_ACCT, "BTCUSD", 0.015, 40_000.0);
    let second = w.held(coin("sell", "limit", ("qty", "0.005"))).await;
    w.live.hold(COIN_ACCT, "BTCUSD", 0.01, 40_000.0);
    let reads = w.order_reads();
    let (_, v) = w.confirm_send(&second).await;
    assert_ne!(v["status"], "sent", "{v}");
    assert!(kept_held(&v), "{v}");
    assert_eq!(
        w.order_reads(),
        reads + 1,
        "read back by its client_order_id"
    );
    assert_eq!(w.places(&w.live), 1);

    // Its Preview is still held: the same sale is sent again.
    let third = second;
    w.live.lose(webull::Call::Order, "connection reset");
    let (s, v) = w.confirm_send(&third).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{v}");
    assert!(err(&v).contains("could not be read back"), "{v}");
    assert!(err(&v).contains("still held"), "not spent: {v}");
    assert_eq!(w.places(&w.live), 1);
    assert_ne!(w.live_row(&first)["state"], "FILLED", "nothing inferred");

    w.live.answer_again(webull::Call::Order);
    w.live.move_to(&cid, "SUBMITTED").unwrap();
    w.live.fill(&cid, 0.006, 50_000.0).unwrap();
    w.live.hold(COIN_ACCT, "BTCUSD", 0.01, 40_000.0);
    let (_, v) = w.send(&third).await;
    assert_eq!(v["status"], "sent", "{v}");
    assert_eq!(w.live_row(&first)["state"], "FILLED");
    assert_eq!(w.places(&w.live), 2);
}

// Order rules A5, C3: Webull may not show a coin sale it has just accepted. Its "no such order"
// frees no coins of one sent less than five minutes ago.
#[tokio::test]
async fn a_live_coin_sale_webull_does_not_show_yet_holds_its_coins_for_five_minutes() {
    let w = world();
    w.coin_ready().await;
    w.live.hold(COIN_ACCT, "BTCUSD", 0.01, 40_000.0);
    let first = w.held(coin("sell", "limit", ("qty", "0.006"))).await;
    assert_eq!(w.confirm_send(&first).await.1["status"], "sent");
    w.live.forget(&w.cid(&first));
    let reads = w.order_reads();
    for _ in 0..3 {
        w.later(60);
        w.get("/api/webull/live/ticket?asset=crypto").await;
    }
    assert!(w.order_reads() >= reads + 2, "asked for alone");
    let all = || w.preview(coin("sell", "limit", ("qty", "0.01")));
    let (s, v) = all().await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{v}");
    assert!(err(&v).contains("0.006 working to sell"), "{v}");
    for _ in 0..4 {
        w.later(60);
        w.get("/api/webull/live/ticket?asset=crypto").await;
    }
    let (s, v) = all().await;
    assert_eq!(s, StatusCode::OK, "{v}");
}

// Order rules A5, C3: an unclear live coin sale Webull kept and filled is still read back by
// the coin view after a day, not taken as gone, and its fill kept; it is never sent again.
#[tokio::test]
async fn an_unclear_live_coin_sale_past_a_day_is_still_read_back() {
    let w = world();
    w.coin_ready().await;
    w.live.hold(COIN_ACCT, "BTCUSD", 0.01, 40_000.0);
    w.live
        .next_place(webull::fake::NextPlace::KeptButLost("timed out".into()));
    w.live.lose(webull::Call::Order, "connection reset");
    let r = w.held(coin("sell", "limit", ("qty", "0.006"))).await;
    assert_eq!(w.confirm_send(&r).await.1["status"], "unclear");
    w.live.answer_again(webull::Call::Order);
    let cid = w.cid(&r);
    w.live.fill(&cid, 0.006, 50_000.0).unwrap();
    w.later(86_400 + 11);
    let reads = w.order_reads();
    w.get("/api/webull/live/ticket?asset=crypto").await;
    assert!(w.order_reads() > reads, "read after a day");
    assert_eq!(w.live_row(&r)["state"], "FILLED");
    assert_eq!(w.places(&w.live), 1);
}

// Order rule A5: the Cancel of a LIVE coin order whose answer was lost goes in the coin lane, so
// a stock order's Cancel right after it is still asked.
#[tokio::test]
async fn an_unclear_live_coin_cancel_never_takes_a_stock_cancel_s_room() {
    let w = world();
    w.coin_ready().await;
    w.live.hold(COIN_ACCT, "BTCUSD", 0.01, 40_000.0);
    w.live
        .next_place(webull::fake::NextPlace::KeptButLost("timed out".into()));
    w.live.lose(webull::Call::Order, "connection reset");
    let coin = w.held(coin("sell", "limit", ("qty", "0.006"))).await;
    assert_eq!(w.confirm_send(&coin).await.1["status"], "unclear");
    w.live.answer_again(webull::Call::Order);
    let stock = w.held(buy_limit("1", "50")).await;
    assert_eq!(w.confirm_send(&stock).await.1["status"], "sent");
    assert_eq!(w.live_row(&coin)["status"], "unclear");
    let pace = webull::TestPace::default();
    let lt: Arc<dyn webull::Transport> = w.live.clone();
    let make: web::webull_ticket::Maker = Arc::new(move |k| {
        webull::Client::with_mode_paced(webull::Mode::Live, k, lt.clone(), &pace)
    });
    w.app.webull.use_live_client(make);
    for r in [&coin, &stock] {
        let (s, v) = w
            .post(
                "/api/webull/live/cancel",
                json!({"id": w.live_row(r)["id"]}),
            )
            .await;
        assert_eq!(s, StatusCode::OK, "{v}");
        assert_eq!(v["words"], "cancel asked", "{v}");
    }
}

// Order rules A5, B1's crypto note: kept coin details that would refuse a live sale are read
// once more, in the room kept for sales. NT kept and still NT: one read, refused. NT kept and
// CO now: one read, and it goes. Kept details that take it: no read. A lot made finer since:
// one read, by count and by a percent that would round to nothing on the old lot.
#[tokio::test]
async fn kept_live_coin_details_that_refuse_a_sale_are_read_once_more() {
    let w = world();
    w.coin_ready().await;
    w.live.hold(COIN_ACCT, "BTCUSD", 0.01, 40_000.0);
    const PICKER: &str = "/api/webull/coins?live=true";
    w.live.coin("BTCUSD", "NT", "0.01", "1");
    w.get(PICKER).await;
    let n = w.coin_profiles();
    let (s, v) = w.preview(coin("sell", "limit", ("qty", "0.001"))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{v}");
    assert!(err(&v).contains("not tradable"), "{v}");
    assert_eq!(w.coin_profiles(), n + 1, "still NT, read once");

    w.get(PICKER).await;
    w.live.coin("BTCUSD", "CO", "0.01", "1");
    let n = w.coin_profiles();
    let r = w.held(coin("sell", "limit", ("qty", "0.001"))).await;
    assert_eq!(w.coin_profiles(), n + 1, "NT kept, CO now");
    assert_eq!(w.confirm_send(&r).await.1["status"], "sent");
    let n = w.coin_profiles();
    let r = w.held(coin("sell", "limit", ("qty", "0.001"))).await;
    assert_eq!(w.coin_profiles(), n, "kept details that take it");
    assert_eq!(w.confirm_send(&r).await.1["status"], "sent");

    w.live.coin("BTCUSD", "OC", "0.01", "1");
    w.live.coin_sizes("BTCUSD", "0.01", "0.01", "10", "100000");
    w.live.hold(COIN_ACCT, "BTCUSD", 0.023, 40_000.0);
    w.get(PICKER).await;
    w.live
        .coin_sizes("BTCUSD", "0.0001", "0.0001", "10", "100000");
    let n = w.coin_profiles();
    let r = w.held(coin("sell", "limit", ("qty", "0.0075"))).await;
    assert_eq!(w.coin_profiles(), n + 1, "off the old lot, on the new");
    assert_eq!(w.confirm_send(&r).await.1["status"], "sent");
    w.live.coin_sizes("BTCUSD", "0.01", "0.01", "10", "100000");
    w.get(PICKER).await;
    w.live
        .coin_sizes("BTCUSD", "0.0001", "0.0001", "10", "100000");
    let n = w.coin_profiles();
    let (s, v) = w.preview(coin("sell", "limit", ("percent", "50"))).await;
    assert_eq!(s, StatusCode::OK, "half of 0.0135 free on the new lot: {v}");
    assert!(v.to_string().contains("0.0067"), "{v}");
    assert_eq!(w.coin_profiles(), n + 1);
}

// Order rule A3: coin details read for one mode are never used for the other, and those kept
// are dropped after ten minutes.
#[tokio::test]
async fn kept_coin_details_stay_in_their_mode_and_drop_after_ten_minutes() {
    let w = world();
    w.coin_ready().await;
    w.live.hold(COIN_ACCT, "BTCUSD", 0.01, 40_000.0);
    w.fake.add_crypto_account(COIN_ACCT, 1_000.0);
    w.fake.coin("BTCUSD", "OC", "0.01", "1");
    w.fake.hold(COIN_ACCT, "BTCUSD", 0.01, 40_000.0);
    let (s, v) = w
        .post("/api/webull/trading", json!({"on": true, "confirm": true}))
        .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let paper_profiles = || {
        w.fake
            .sent
            .lock()
            .unwrap()
            .iter()
            .filter(|s| s.url.contains("/trading/instruments/crypto/profiles/list"))
            .count()
    };
    w.get("/api/webull/coins?live=false").await;
    let (n, p) = (w.coin_profiles(), paper_profiles());
    assert!(p > 0, "the paper picker read paper's");
    let r = w.held(coin("sell", "limit", ("qty", "0.001"))).await;
    assert_eq!(w.coin_profiles(), n + 1, "paper's details are not live's");
    assert_eq!(w.confirm_send(&r).await.1["status"], "sent");
    let n = w.coin_profiles();
    w.later(599);
    w.held(coin("sell", "limit", ("qty", "0.001"))).await;
    assert_eq!(w.coin_profiles(), n, "kept under ten minutes");
    w.later(2);
    w.held(coin("sell", "limit", ("qty", "0.001"))).await;
    assert_eq!(w.coin_profiles(), n + 1, "read again past ten minutes");
    assert_eq!(paper_profiles(), p, "live reads none of paper's");
}

// Order rules A5, A6: a live coin sale held at its Preview whose coins are gone by its Send is
// refused there with nothing placed, with the crypto switch off.
#[tokio::test]
async fn a_live_coin_sale_whose_coins_went_after_its_preview_is_refused_at_the_send() {
    let w = world();
    w.coin_ready().await;
    w.live.hold(COIN_ACCT, "BTCUSD", 0.01, 40_000.0);
    let r = w.held(coin("sell", "limit", ("qty", "0.006"))).await;
    w.live.hold(COIN_ACCT, "BTCUSD", 0.005, 40_000.0);
    let (s, v) = w.crypto_on(false).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let (_, v) = w.confirm_send(&r).await;
    assert_ne!(v["status"], "sent", "{v}");
    assert!(kept_held(&v), "{v}");
    assert_eq!(w.places(&w.live), 0);
}

// Order rule A5: the coin picker's reads of Webull's coin details leave room for a sale's. With
// the picker at its share of the local allowance, a LIMIT sale of a coin it listed goes on the
// details it read, a sale of one it did not list reads them in the room kept for sales, and a
// buy is refused as before.
#[tokio::test]
async fn picker_traffic_leaves_room_for_a_coin_sale_and_a_buy_is_refused() {
    let w = world();
    w.coin_ready().await;
    w.live.coin("WIFUSD", "OC", "0.0001", "1");
    w.live.hold(COIN_ACCT, "BTCUSD", 0.01, 40_000.0);
    w.live.hold(COIN_ACCT, "WIFUSD", 100.0, 2.0);
    let pace = webull::TestPace::default();
    let lt: Arc<dyn webull::Transport> = w.live.clone();
    let make: web::webull_ticket::Maker = Arc::new(move |k| {
        webull::Client::with_mode_paced(webull::Mode::Live, k, lt.clone(), &pace)
    });
    w.app.webull.use_live_client(make);
    for _ in 0..60 {
        w.get("/api/webull/coins?live=true").await;
    }
    let picked = w.coin_profiles();
    assert_eq!(
        picked,
        60 - webull::COINS_KEPT_FOR_SALES,
        "the picker's share"
    );
    let r = w.held(coin("sell", "limit", ("qty", "0.001"))).await;
    assert_eq!(w.confirm_send(&r).await.1["status"], "sent");
    assert_eq!(w.coin_profiles(), picked, "on the details the picker read");
    let r = w
        .held(
            json!({"symbol": "WIFUSD", "side": "sell", "order_type": "limit",
            "qty": "10", "limit_price": "2", "asset": "crypto"}),
        )
        .await;
    assert_eq!(w.confirm_send(&r).await.1["status"], "sent");
    assert_eq!(
        w.coin_profiles(),
        picked + 1,
        "read in the room kept for sales"
    );
    let (s, v) = w.preview(coin("buy", "limit", ("qty", "0.001"))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "a buy reads its own: {v}");
    assert_eq!(w.places(&w.live), 2);
}

// Order rules A5, C3: a live sale by a percent of the coins free, previewed right after an
// earlier sale filled with no view between, is held on its first try at the size the fill
// leaves: the earlier sale filled whole, or in part with the rest cancelled.
#[tokio::test]
async fn a_live_percent_coin_sale_right_after_a_fill_is_held_at_its_size_on_the_first_try() {
    for (ioc, want) in [(None, "0.004"), (Some(0.001), "0.0045")] {
        let w = world();
        w.coin_ready().await;
        w.live.hold(COIN_ACCT, "BTCUSD", 0.01, 40_000.0);
        if let Some(q) = ioc {
            w.live.ioc_fills_at_most("BTCUSD", q);
        }
        let first = w.held(coin("sell", "market", ("qty", "0.002"))).await;
        assert_eq!(w.confirm_send(&first).await.1["status"], "sent");
        let (s, v) = w.preview(coin("sell", "market", ("percent", "50"))).await;
        assert_eq!(s, StatusCode::OK, "{want}: {v}");
        assert_eq!(v["terms"]["qty"], want, "{v}");
        let r = ref_of(&v);
        assert_eq!(w.confirm_send(&r).await.1["status"], "sent");
        assert_eq!(w.places(&w.live), 2);
        assert!(placed(&w.live, 1).contains(want), "{}", placed(&w.live, 1));
    }
}

// Order rules A5, C1: an earlier live coin sale on Webull's open list that fills, whole or in
// part, between the Send's open-orders read and its positions read never spends a confirmed exit
// that fits; where the coins really went, the Send is refused with nothing placed.
#[tokio::test]
async fn a_fill_between_the_send_s_two_reads_never_spends_a_live_coin_exit_that_fits() {
    for case in ["whole", "part", "went"] {
        let w = world();
        w.coin_ready().await;
        w.live.hold(COIN_ACCT, "BTCUSD", 0.01, 40_000.0);
        let first = w.held(coin("sell", "limit", ("qty", "0.006"))).await;
        assert_eq!(w.confirm_send(&first).await.1["status"], "sent");
        let cid = w.cid(&first);
        let exit = w.held(coin("sell", "limit", ("qty", "0.004"))).await;
        assert_eq!(w.arm(&exit).await.0, StatusCode::OK);
        let live = w.live.clone();
        *w.live_peek.on_call.lock().unwrap() = Some((
            webull::Call::Positions,
            Box::new(move || match case {
                "whole" => live.fill(&cid, 0.006, 50_000.0).unwrap(),
                "part" => live.fill(&cid, 0.002, 50_000.0).unwrap(),
                _ => live.hold(COIN_ACCT, "BTCUSD", 0.008, 40_000.0),
            }),
        ));
        let (_, v) = w.send(&exit).await;
        if case == "went" {
            assert_ne!(v["status"], "sent", "{v}");
            assert!(kept_held(&v), "{v}");
            assert_eq!(w.places(&w.live), 1);
        } else {
            assert_eq!(v["status"], "sent", "{case}: {v}");
            assert_eq!(w.places(&w.live), 2, "{case}");
            assert!(
                placed(&w.live, 1).contains("\"0.004\""),
                "{case}: {}",
                placed(&w.live, 1)
            );
        }
    }
}

// Order rules A5, A1: a live percent coin sale previewed as a resting sale on Webull's open list
// fills, whole or in part, between the open-orders and positions reads, is sized from a settled
// read: 100% of the 0.004 free, and that is what goes; with every coin held by the working sale it
// is refused as nothing to sell.
#[tokio::test]
async fn a_live_percent_coin_sale_previewed_as_a_listed_sale_fills_is_sized_from_a_settled_read() {
    for case in ["whole", "part", "none"] {
        let w = world();
        w.coin_ready().await;
        let held = if case == "none" { 0.006 } else { 0.01 };
        w.live.hold(COIN_ACCT, "BTCUSD", held, 40_000.0);
        let first = w.held(coin("sell", "limit", ("qty", "0.006"))).await;
        assert_eq!(w.confirm_send(&first).await.1["status"], "sent");
        let cid = w.cid(&first);
        let live = w.live.clone();
        *w.live_peek.on_call.lock().unwrap() = Some((
            webull::Call::Positions,
            Box::new(move || match case {
                "whole" => live.fill(&cid, 0.006, 50_000.0).unwrap(),
                "part" => live.fill(&cid, 0.002, 50_000.0).unwrap(),
                _ => {}
            }),
        ));
        let (s, v) = w.preview(coin("sell", "market", ("percent", "100"))).await;
        if case == "none" {
            assert_eq!(s, StatusCode::BAD_REQUEST, "{v}");
            assert!(err(&v).contains("nothing to sell"), "{v}");
            assert_eq!(w.places(&w.live), 1);
            continue;
        }
        assert_eq!(s, StatusCode::OK, "{case}: {v}");
        assert_eq!(v["terms"]["qty"], "0.004", "{case}: {v}");
        let r = v["ref"].as_str().unwrap().to_string();
        assert_eq!(w.confirm_send(&r).await.1["status"], "sent");
        assert_eq!(w.places(&w.live), 2, "{case}");
        assert!(placed(&w.live, 1).contains("\"0.004\""), "{case}");
    }
}

// Order rules A5, C1: an earlier live sale A filled with no view, and a second B on the open
// list fills, whole or in part, between the reads made after A is read back: a confirmed exit
// that fits goes once, on its first Send, B read back too. Where the coins really went it stops
// with its Preview still held.
#[tokio::test]
async fn a_sale_filling_as_the_account_is_read_again_never_spends_a_live_coin_exit_that_fits() {
    for case in ["whole", "part", "went"] {
        let w = world();
        w.coin_ready().await;
        w.live.hold(COIN_ACCT, "BTCUSD", 0.01, 40_000.0);
        let mut cids = vec![];
        for q in ["0.002", "0.006"] {
            let r = w.held(coin("sell", "limit", ("qty", q))).await;
            assert_eq!(w.confirm_send(&r).await.1["status"], "sent");
            cids.push(w.cid(&r));
        }
        let exit = w.held(coin("sell", "limit", ("qty", "0.002"))).await;
        assert_eq!(w.arm(&exit).await.0, StatusCode::OK);
        if case == "went" {
            w.live.hold(COIN_ACCT, "BTCUSD", 0.007, 40_000.0);
        } else {
            w.live.fill(&cids[0], 0.002, 50_000.0).unwrap();
            let (live, peek) = (w.live.clone(), w.live_peek.clone());
            let b = cids[1].clone();
            let q = if case == "part" { 0.002 } else { 0.006 };
            *w.live_peek.on_call.lock().unwrap() = Some((
                webull::Call::Order,
                Box::new(move || {
                    *peek.on_call.lock().unwrap() = Some((
                        webull::Call::Positions,
                        Box::new(move || live.fill(&b, q, 50_000.0).unwrap()),
                    ));
                }),
            ));
        }
        let (_, v) = w.send(&exit).await;
        if case == "went" {
            assert!(kept_held(&v), "{v}");
            assert_eq!(w.places(&w.live), 2);
        } else {
            assert_eq!(v["status"], "sent", "{case}: {v}");
            assert_eq!(w.places(&w.live), 3, "{case}");
            assert!(placed(&w.live, 2).contains("\"0.002\""), "{case}");
        }
    }
}

// Order rules A5, D3: a live coin view never waits for stock rows looked up alone: with five
// stock orders that finished since they were last listed, under Webull's real pace, the coin
// form's view answers at once with its crypto account, and a held coin exit sends once.
#[tokio::test]
async fn finished_stock_orders_never_keep_a_live_coin_view_waiting() {
    let w = world();
    w.coin_ready().await;
    w.live.hold(COIN_ACCT, "BTCUSD", 0.01, 40_000.0);
    w.spy_quote(50.0, 49.99, 50.01, 1);
    let mut stock = vec![];
    for _ in 0..5 {
        let r = w.held(buy_limit("1", "50")).await;
        assert_eq!(w.confirm_send(&r).await.1["status"], "sent");
        stock.push(w.cid(&r));
    }
    w.later(11);
    let (_, v) = w.get("/api/webull/live/ticket").await;
    assert_eq!(v["whole"], true, "{v}");
    for c in &stock {
        w.live.fill(c, 1.0, 50.0).unwrap();
    }
    let exit = w.held(coin("sell", "market", ("qty", "0.001"))).await;
    assert_eq!(w.arm(&exit).await.0, StatusCode::OK);
    let pace = webull::TestPace::default();
    let lt: Arc<dyn webull::Transport> = w.live_peek.clone();
    let make: web::webull_ticket::Maker = Arc::new(move |k| {
        webull::Client::with_mode_paced(webull::Mode::Live, k, lt.clone(), &pace)
    });
    w.app.webull.use_live_client(make);
    let reads = w.order_reads();
    w.later(11);
    let started = std::time::Instant::now();
    let (s, v) = w.get_now("/api/webull/live/ticket?asset=crypto").await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "{:?}",
        started.elapsed()
    );
    assert_eq!(v["crypto_account"]["account_id"], COIN_ACCT, "{v}");
    assert_eq!(
        w.order_reads(),
        reads,
        "no stock row read for the coin view"
    );
    let (_, v) = w.send(&exit).await;
    assert_eq!(v["status"], "sent", "{v}");
    assert_eq!(w.places(&w.live), 6);
}

// Order rules A5, D3: five working live coin sales Webull's open list does not show, read alone
// under Webull's real pace, with the order reads answering in time or late, never keep the live
// coin view past the screen's 8 seconds, with or without a stock account on the key, so a held
// exit Preview stays usable and sends.
#[tokio::test]
async fn coin_rows_never_keep_a_live_coin_view_past_its_time() {
    for (stock, slow) in [(true, false), (true, true), (false, false), (false, true)] {
        let w = world();
        w.coin_ready().await;
        w.live.hold(COIN_ACCT, "BTCUSD", 0.01, 40_000.0);
        if !stock {
            w.live.drop_account(webull::fake::CASH_ACCOUNT);
            w.live.drop_account(webull::fake::MARGIN_ACCOUNT);
        }
        let mut cids = vec![];
        for _ in 0..5 {
            let r = w.held(coin("sell", "limit", ("qty", "0.001"))).await;
            assert_eq!(w.confirm_send(&r).await.1["status"], "sent");
            let cid = w.cid(&r);
            w.live.move_to(&cid, "PENDING").unwrap();
            cids.push(cid);
        }
        let exit = w.held(coin("sell", "market", ("qty", "0.001"))).await;
        assert_eq!(w.arm(&exit).await.0, StatusCode::OK);
        let pace = webull::TestPace::default();
        let lt: Arc<dyn webull::Transport> = w.live_peek.clone();
        let make: web::webull_ticket::Maker = Arc::new(move |k| {
            webull::Client::with_mode_paced(webull::Mode::Live, k, lt.clone(), &pace)
        });
        w.app.webull.use_live_client(make);
        if slow {
            *w.live_peek.delay.lock().unwrap() =
                Some((webull::Call::Order, Duration::from_secs(6)));
        }
        for n in 0..4 {
            w.later(11);
            let started = std::time::Instant::now();
            let (s, v) = w.get_now("/api/webull/live/ticket?asset=crypto").await;
            assert_eq!(s, StatusCode::OK, "{v}");
            assert!(
                started.elapsed() < Duration::from_secs(6),
                "view {n}, stock {stock}, slow {slow}: {:?}",
                started.elapsed()
            );
            if n == 0 {
                let (_, v) = w.send(&exit).await;
                assert_eq!(v["status"], "sent", "stock {stock}, slow {slow}: {v}");
            }
        }
        *w.live_peek.delay.lock().unwrap() = None;
        if slow {
            w.app.webull.coin_reads_done().await;
            continue;
        }
        // The coin lane reads one row each 2 seconds and never sleeps: later views read the rest.
        let asked = || -> Vec<String> {
            w.live
                .sent
                .lock()
                .unwrap()
                .iter()
                .filter(|s| s.url.contains("/trading/orders/get"))
                .map(|s| s.url.clone())
                .collect()
        };
        for _ in 0..12 {
            w.app.webull.coin_reads_done().await;
            if cids.iter().all(|c| asked().iter().any(|q| q.contains(c))) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(2100)).await;
            w.later(11);
            w.get_now("/api/webull/live/ticket?asset=crypto").await;
        }
        w.app.webull.coin_reads_done().await;
        let asked = asked();
        for c in &cids {
            assert!(asked.iter().any(|q| q.contains(c)), "{c} read: {asked:?}");
        }
    }
}

// Order rule A3: coin details LIVE read are never used for a paper sale: its Preview reads
// paper's own, and asks LIVE nothing.
#[tokio::test]
async fn coin_details_warmed_in_live_are_not_used_for_a_paper_sale() {
    let w = world();
    w.coin_ready().await;
    w.get("/api/webull/coins?live=true").await;
    w.fake.coin("BTCUSD", "OC", "0.01", "1");
    w.fake.add_crypto_account(COIN_ACCT, 1_000.0);
    w.fake.hold(COIN_ACCT, "BTCUSD", 0.01, 40_000.0);
    let (s, v) = w
        .post("/api/webull/trading", json!({"on": true, "confirm": true}))
        .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let live_before = w.live.sent.lock().unwrap().len();
    let paper_details = |w: &World| {
        w.fake
            .sent
            .lock()
            .unwrap()
            .iter()
            .filter(|s| s.url.contains("/trading/instruments/crypto/profiles/list"))
            .count()
    };
    let n = paper_details(&w);
    let (s, v) = w
        .post(
            "/api/webull/preview",
            coin("sell", "limit", ("qty", "0.001")),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(paper_details(&w), n + 1, "paper reads its own");
    assert_eq!(
        w.live.sent.lock().unwrap().len(),
        live_before,
        "LIVE asked nothing"
    );
}

fn webull_cards(v: &Value, live: bool) -> Vec<Value> {
    v["accounts"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|a| a["broker"] == "Webull" && a["live"] == live)
        .cloned()
        .collect()
}

// Order rule A5: while the ticket has looked within 30 s, the money strip and the Accounts page ask
// Webull nothing, in either lane, with two stock accounts and the crypto account listed. They show what the ticket's own looks last read,
// and the crypto account named, unread. An otherwise ready stock exit and coin sale, on a paced
// client, then need no extra retry: with the strip and page asked between every step, each
// Preview and Send takes no Webull two-second wait more than the same sale with them closed.
#[tokio::test]
async fn the_strip_and_the_page_ask_webull_nothing_and_a_ready_exit_and_coin_sale_wait_for_none() {
    let w = world();
    w.coin_ready().await;
    w.live.hold(COIN_ACCT, "BTCUSD", 0.01, 40_000.0);
    w.live.set_cash(webull::fake::CASH_ACCOUNT, 1000.0);
    w.live.hold(webull::fake::CASH_ACCOUNT, "SPY", 3.0, 50.0);
    w.spy_quote(50.0, 49.99, 50.01, 1);
    for q in ["", "?account_id=SBXMRGN0002"] {
        let (s, v) = w.get(&format!("/api/webull/live/ticket{q}")).await;
        assert_eq!(s, StatusCode::OK, "{v}");
    }

    let pace = webull::TestPace::default();
    let lt: Arc<dyn webull::Transport> = w.live.clone();
    let make: web::webull_ticket::Maker = Arc::new(move |k| {
        webull::Client::with_mode_paced(webull::Mode::Live, k, lt.clone(), &pace)
    });
    w.app.webull.use_live_client(make);
    let control = exit_and_coin_sale(&w, false).await;
    // A Send leaves its account's look to be made again: the ticket, open, looks again.
    w.later(11);
    w.spy_quote(50.0, 49.99, 50.01, 1);
    w.coin_quote(49_990.0, 50_010.0, 1);
    for q in ["", "?account_id=SBXMRGN0002"] {
        let (s, v) = w.get(&format!("/api/webull/live/ticket{q}")).await;
        assert_eq!(s, StatusCode::OK, "{v}");
    }
    tokio::time::sleep(Duration::from_millis(2100)).await;

    let calls = w.live.sent.lock().unwrap().len();
    let (s, v) = w.get("/api/accounts?read=1").await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let schwab_read = w.schwab.count();
    let mut page = Value::Null;
    for _ in 0..3 {
        let (s, v) = w.get("/api/accounts").await;
        assert_eq!(s, StatusCode::OK, "{v}");
        let (s, v) = w.get("/api/accounts?read=1").await;
        assert_eq!(s, StatusCode::OK, "{v}");
        page = v;
    }
    assert_eq!(
        w.live.sent.lock().unwrap().len(),
        calls,
        "the strip and the page asked Webull nothing"
    );
    assert_eq!(
        w.schwab.count(),
        schwab_read,
        "the page reads Schwab at most every 30 s"
    );
    let cards = webull_cards(&page, true);
    let stock: Vec<&Value> = cards.iter().filter(|a| a["kind"] == "stock").collect();
    assert_eq!(stock.len(), 2, "{page}");
    for a in &stock {
        assert_eq!(a["read"], true, "the ticket's own look: {a}");
        assert!(!a["read_at"].is_null(), "{a}");
    }
    let coin_card = cards.iter().find(|a| a["kind"] == "crypto").unwrap();
    assert_eq!(coin_card["read"], false, "{coin_card}");
    assert!(
        coin_card["problem"]
            .as_str()
            .unwrap()
            .contains("coin sales"),
        "{coin_card}"
    );
    assert!(!page.to_string().contains("BTCUSD"), "{page}");

    let with_page = exit_and_coin_sale(&w, true).await;
    let steps = ["exit Preview", "coin Preview", "exit Send", "coin Send"];
    for ((step, with), alone) in steps.iter().zip(with_page).zip(control) {
        assert!(
            with < alone + Duration::from_millis(1000),
            "{step}: {with:?} with the strip and page open, {alone:?} without"
        );
    }
    assert_eq!(w.places(&w.live), 4);
}

/// A stock exit and a coin sale, each Preview and Send timed; `page` asks the page and the strip
/// between them.
async fn exit_and_coin_sale(w: &World, page: bool) -> [Duration; 4] {
    let timed = std::time::Instant::now;
    let ask = || async {
        if page {
            w.get("/api/accounts?read=1").await;
            w.get("/api/accounts").await;
        }
    };
    ask().await;
    let t = timed();
    let exit = w.held(sale(("qty", "1"))).await;
    let exit_preview = t.elapsed();
    ask().await;
    let t = timed();
    let coin_ref = w.held(coin("sell", "limit", ("qty", "0.001"))).await;
    let coin_preview = t.elapsed();
    tokio::time::sleep(Duration::from_millis(2100)).await;
    let mut sends = vec![];
    for r in [&exit, &coin_ref] {
        ask().await;
        let t = timed();
        let (s, v) = w.confirm_send(r).await;
        assert_eq!(s, StatusCode::OK, "{v}");
        assert_eq!(v["status"], "sent", "{v}");
        sends.push(t.elapsed());
    }
    tokio::time::sleep(Duration::from_millis(2100)).await;
    [exit_preview, coin_preview, sends[0], sends[1]]
}

// Order rule A5: a newly opened ticket is never left with a view the strip's read made. The
// ticket's own first look is held at Webull's balance read; the strip answers at once meanwhile
// and asks nothing, and the ticket's look ends whole, so its exit previews.
#[tokio::test]
async fn a_new_ticket_looks_for_itself_while_the_strip_answers_and_its_exit_previews() {
    let w = world();
    w.live_ready().await;
    w.live.set_cash(webull::fake::CASH_ACCOUNT, 1000.0);
    w.live.hold(webull::fake::CASH_ACCOUNT, "SPY", 3.0, 50.0);
    w.spy_quote(50.0, 49.99, 50.01, 1);
    let (s, v) = w.get("/api/accounts").await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let cards = webull_cards(&v, true);
    assert_eq!(cards.len(), 1, "{v}");
    assert_eq!(cards[0]["read"], false, "{v}");
    assert!(
        cards[0]["problem"]
            .as_str()
            .unwrap()
            .contains("not read yet"),
        "{v}"
    );
    let calls = w.live.sent.lock().unwrap().len();
    let (entered_tx, entered) = tokio::sync::oneshot::channel();
    let (release, release_rx) = std::sync::mpsc::channel();
    *w.live_peek.pause.lock().unwrap() = Some(Pause {
        call: webull::Call::Balance,
        entered: entered_tx,
        release: release_rx,
    });
    let (ticket, ()) = tokio::join!(w.get("/api/webull/live/ticket"), async {
        tokio::time::timeout(Duration::from_secs(10), entered)
            .await
            .expect("the ticket looks")
            .unwrap();
        let held_at = w.live.sent.lock().unwrap().len();
        let (s, v) = tokio::time::timeout(Duration::from_secs(2), w.get_now("/api/accounts"))
            .await
            .expect("the strip never waits on the ticket's look");
        assert_eq!(s, StatusCode::OK, "{v}");
        assert_eq!(
            w.live.sent.lock().unwrap().len(),
            held_at,
            "the strip asked nothing"
        );
        let _ = release.send(());
    });
    assert_eq!(ticket.0, StatusCode::OK, "{}", ticket.1);
    assert!(ticket.1["problem"].is_null(), "{}", ticket.1);
    assert!(ticket.1.to_string().contains("SPY"), "{}", ticket.1);
    assert!(
        w.live.sent.lock().unwrap().len() > calls,
        "the ticket read for itself"
    );
    let (s, v) = w.get("/api/accounts").await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(webull_cards(&v, true)[0]["read"], true, "{v}");
    let (s, v) = w.preview(sale(("qty", "1"))).await;
    assert_eq!(s, StatusCode::OK, "{v}");
}

/// Every request a fake was asked since the first `n`, as "METHOD url".
fn sent_since(f: &Fake, n: usize) -> Vec<String> {
    f.sent.lock().unwrap()[n..]
        .iter()
        .map(|s| format!("{} {}", s.method, s.url))
        .collect()
}

fn sent_count(f: &Fake) -> usize {
    f.sent.lock().unwrap().len()
}

fn only_balances(asked: &[String]) -> bool {
    asked
        .iter()
        .all(|a| a.starts_with("GET ") && a.contains("/trading/assets/balances/get"))
}

fn balances_asked(f: &Fake) -> usize {
    sent_since(f, 0)
        .iter()
        .filter(|a| a.contains("/trading/assets/balances/get"))
        .count()
}

/// A GET of the accounts, then the money reads it started, done.
async fn accounts_read(w: &World, path: &str) -> Value {
    let (s, v) = w.get(path).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    w.app.webull.money_reads_done().await;
    v
}

fn card_of(v: &Value, account: &str) -> Value {
    webull_cards(v, true)
        .into_iter()
        .find(|a| a["key"].as_str().unwrap().ends_with(account))
        .unwrap()
}

/// The live client made paced and through the peek, so a read can be held at Webull.
fn paced_live(w: &World) -> webull::TestPace {
    let pace = webull::TestPace::default();
    let lt: Arc<dyn webull::Transport> = w.live_peek.clone();
    let kept = pace.clone();
    let make: web::webull_ticket::Maker = Arc::new(move |k| {
        webull::Client::with_mode_paced(webull::Mode::Live, k, lt.clone(), &kept)
    });
    w.app.webull.use_live_client(make);
    pace
}

/// The next Balance call's arrival at Webull, and its release.
type Held = (
    tokio::sync::oneshot::Receiver<()>,
    std::sync::mpsc::Sender<()>,
);

fn hold_next_balance(w: &World) -> Held {
    let (entered_tx, entered) = tokio::sync::oneshot::channel();
    let (release, release_rx) = std::sync::mpsc::channel();
    *w.live_peek.pause.lock().unwrap() = Some(Pause {
        call: webull::Call::Balance,
        entered: entered_tx,
        release: release_rx,
    });
    (entered, release)
}

// The Webull money reader, LIVE: only Balance, of one stock account a GET, never the crypto
// account or any other call; each funded account about once a minute; an account whose last read
// showed $0 only once the page's open or Refresh asks, joining again once it shows money; never
// within 30 s of the ticket's work. With the switch off it still reads, and the card says orders
// are blocked. Signed out, without a key or without the access token it asks nothing.
#[tokio::test]
async fn the_webull_money_reader_reads_only_balances_of_funded_accounts_about_once_a_minute() {
    use webull::fake::MARGIN_ACCOUNT;
    let w = world();
    w.live.add_crypto_account(COIN_ACCT, 1_000.0);
    w.live_ready().await;
    w.live.set_cash(CASH_ACCOUNT, 1000.0);
    w.live.set_cash(MARGIN_ACCOUNT, 0.0);
    let n = sent_count(&w.live);
    let v = accounts_read(&w, "/api/accounts").await;
    assert_eq!(sent_since(&w.live, n), Vec::<String>::new(), "no list yet");
    assert!(
        webull_cards(&v, true)[0]["problem"]
            .as_str()
            .unwrap()
            .contains("not read yet"),
        "{v}"
    );
    let (s, v) = w.get("/api/webull/live/ticket").await;
    assert_eq!(s, StatusCode::OK, "{v}");
    w.later(29);
    let n = sent_count(&w.live);
    accounts_read(&w, "/api/accounts").await;
    assert_eq!(
        sent_since(&w.live, n),
        Vec::<String>::new(),
        "the ticket looked within 30 s"
    );
    w.later(1);
    let n = sent_count(&w.live);
    for _ in 0..3 {
        let m = sent_count(&w.live);
        accounts_read(&w, "/api/accounts").await;
        assert!(sent_count(&w.live) - m <= 1, "one account a GET");
    }
    let read = sent_since(&w.live, n);
    assert!(only_balances(&read), "{read:?}");
    assert_eq!(read.len(), 2, "{read:?}");
    assert!(read[0].contains(CASH_ACCOUNT), "{read:?}");
    assert!(read[1].contains(MARGIN_ACCOUNT), "{read:?}");
    let v = accounts_read(&w, "/api/accounts").await;
    let cash = card_of(&v, CASH_ACCOUNT);
    assert!(
        cash["figures"][0]["src"]
            .as_str()
            .unwrap()
            .contains("money reader"),
        "{cash}"
    );
    assert_eq!(cash["blocked"], Value::Null, "{cash}");
    assert_eq!(cash["age_s"], 0, "{cash}");
    assert_eq!(cash["positions_age_s"], 30, "the look's positions: {cash}");
    assert_eq!(
        card_of(&v, MARGIN_ACCOUNT)["note"],
        "$0: read when opened",
        "{v}"
    );
    assert_eq!(card_of(&v, COIN_ACCT)["read"], false, "{v}");

    w.later(60);
    let n = sent_count(&w.live);
    for _ in 0..3 {
        accounts_read(&w, "/api/accounts").await;
    }
    let asked = sent_since(&w.live, n);
    assert_eq!(asked.len(), 1, "the $0 account is skipped: {asked:?}");
    assert!(asked[0].contains(CASH_ACCOUNT), "{asked:?}");

    w.live.set_cash(MARGIN_ACCOUNT, 50.0);
    let n = sent_count(&w.live);
    accounts_read(&w, "/api/accounts?read=1").await;
    accounts_read(&w, "/api/accounts").await;
    let asked = sent_since(&w.live, n);
    let v = accounts_read(&w, "/api/accounts").await;
    assert!(only_balances(&asked), "{asked:?}");
    assert!(
        asked.iter().any(|a| a.contains(MARGIN_ACCOUNT)),
        "Refresh reads the $0 account: {asked:?}"
    );
    assert_eq!(card_of(&v, MARGIN_ACCOUNT)["note"], Value::Null, "{v}");
    w.later(60);
    let n = sent_count(&w.live);
    for _ in 0..3 {
        accounts_read(&w, "/api/accounts").await;
    }
    assert_eq!(sent_since(&w.live, n).len(), 2, "both funded now");

    let (s, v) = w.live_on(false).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    w.later(60);
    let n = sent_count(&w.live);
    accounts_read(&w, "/api/accounts").await;
    let v = accounts_read(&w, "/api/accounts").await;
    let asked = sent_since(&w.live, n);
    assert_eq!(asked.len(), 2, "switch off, still read: {asked:?}");
    assert!(only_balances(&asked), "{asked:?}");
    for id in [CASH_ACCOUNT, MARGIN_ACCOUNT] {
        let c = card_of(&v, id);
        assert_eq!(c["blocked"], "ticket off: orders blocked", "{c}");
        assert_eq!(c["read"], true, "{c}");
    }

    w.later(60);
    let n = sent_count(&w.live);
    let (s, _) = w.call("GET", "/api/accounts", None, false).await;
    assert_ne!(s, StatusCode::OK);
    w.app.webull.money_reads_done().await;
    assert_eq!(sent_count(&w.live), n, "signed out, nothing asked");
    let env = std::fs::read_to_string(w.dir.path().join(".env")).unwrap();
    std::fs::write(w.dir.path().join(".env"), "").unwrap();
    accounts_read(&w, "/api/accounts").await;
    assert_eq!(sent_count(&w.live), n, "no key, nothing asked");
    std::fs::write(w.dir.path().join(".env"), env).unwrap();
    w.later(60);
    std::fs::remove_file(w.dir.path().join("data/webull_live/token.key")).unwrap();
    accounts_read(&w, "/api/accounts").await;
    assert_eq!(sent_count(&w.live), n, "no access token, nothing asked");
}

// Order rule A5: a ready stock exit and a coin sale, on a paced client, wait for no money read:
// with the reader's Balance read held at Webull through both, each Preview and Send takes no
// longer than the same sale with no reader. Exits read no Balance, and coin sales read in the
// coin lane.
#[tokio::test]
async fn a_ready_exit_and_coin_sale_wait_for_no_webull_money_read_under_way() {
    let w = world();
    w.coin_ready().await;
    w.live.hold(COIN_ACCT, "BTCUSD", 0.01, 40_000.0);
    w.live.set_cash(CASH_ACCOUNT, 1000.0);
    w.live.hold(CASH_ACCOUNT, "SPY", 3.0, 50.0);
    w.spy_quote(50.0, 49.99, 50.01, 1);
    let views = || async {
        for q in ["", "?account_id=SBXMRGN0002"] {
            let (s, v) = w.get(&format!("/api/webull/live/ticket{q}")).await;
            assert_eq!(s, StatusCode::OK, "{v}");
        }
    };
    views().await;
    paced_live(&w);
    let control = exit_and_coin_sale(&w, false).await;
    // The strip, asking every 15 s, sees the Sends: the reader is quiet for 30 s from then.
    accounts_read(&w, "/api/accounts").await;
    // A Send leaves its account's look to be made again: the ticket, open, looks again.
    w.later(11);
    w.spy_quote(50.0, 49.99, 50.01, 1);
    w.coin_quote(49_990.0, 50_010.0, 1);
    views().await;
    w.later(31);
    w.spy_quote(50.0, 49.99, 50.01, 1);
    w.coin_quote(49_990.0, 50_010.0, 1);
    tokio::time::sleep(Duration::from_millis(2100)).await;

    let n = sent_count(&w.live);
    let (entered, release) = hold_next_balance(&w);
    let (s, v) = w.get_now("/api/accounts").await;
    assert_eq!(s, StatusCode::OK, "{v}");
    tokio::time::timeout(Duration::from_secs(10), entered)
        .await
        .expect("the reader asks a balance")
        .unwrap();
    let during = exit_and_coin_sale(&w, false).await;
    let _ = release.send(());
    w.app.webull.money_reads_done().await;
    let asked = sent_since(&w.live, n);
    assert_eq!(
        asked
            .iter()
            .filter(|a| a.contains("/trading/assets/balances/get") && a.contains(CASH_ACCOUNT))
            .count(),
        1,
        "the reader's one read: {asked:?}"
    );
    let steps = ["exit Preview", "coin Preview", "exit Send", "coin Send"];
    for ((step, with), alone) in steps.iter().zip(during).zip(control) {
        assert!(
            with < alone + Duration::from_millis(1000),
            "{step}: {with:?} with a money read under way, {alone:?} without"
        );
    }
    assert_eq!(w.places(&w.live), 4);
}

// A ticket opened right after the reader read its account takes that read: it asks Webull no
// Balance and waits for no pace, its look is whole and its exit previews. Opened on another account
// it waits Webull's two seconds once, no more. Opened while the reader's read of its account is
// still at Webull, it takes that read as it lands.
#[tokio::test]
async fn a_ticket_opened_right_after_a_webull_money_read_takes_it_and_its_exit_previews() {
    use webull::fake::MARGIN_ACCOUNT;
    let w = world();
    w.live_ready().await;
    w.live.set_cash(CASH_ACCOUNT, 1000.0);
    w.live.set_cash(MARGIN_ACCOUNT, 500.0);
    w.live.hold(CASH_ACCOUNT, "SPY", 3.0, 50.0);
    w.spy_quote(50.0, 49.99, 50.01, 1);
    for q in ["?account_id=SBXMRGN0002", ""] {
        let (s, v) = w.get(&format!("/api/webull/live/ticket{q}")).await;
        assert_eq!(s, StatusCode::OK, "{v}");
    }
    paced_live(&w);
    let opened = |q: &'static str| {
        let w = &w;
        async move {
            let t = std::time::Instant::now();
            let (s, v) = w.get(&format!("/api/webull/live/ticket{q}")).await;
            assert_eq!(s, StatusCode::OK, "{v}");
            assert!(v["problem"].is_null(), "{v}");
            (t.elapsed(), v)
        }
    };

    w.later(31);
    w.spy_quote(50.0, 49.99, 50.01, 1);
    tokio::time::sleep(Duration::from_millis(2100)).await;
    let n = sent_count(&w.live);
    accounts_read(&w, "/api/accounts").await;
    let asked = sent_since(&w.live, n);
    assert_eq!(asked.len(), 1, "{asked:?}");
    assert!(asked[0].contains(CASH_ACCOUNT), "{asked:?}");
    let b = balances_asked(&w.live);
    let (took, v) = opened("").await;
    assert!(took < Duration::from_millis(1000), "{took:?}");
    assert_eq!(balances_asked(&w.live), b, "the look asked no balance");
    assert_eq!(v["account"]["cash"], 1000.0, "{v}");
    assert!(v.to_string().contains("SPY"), "{v}");
    let (s, v) = w.preview(sale(("qty", "1"))).await;
    assert_eq!(s, StatusCode::OK, "{v}");

    w.later(31);
    w.spy_quote(50.0, 49.99, 50.01, 1);
    tokio::time::sleep(Duration::from_millis(2100)).await;
    let n = sent_count(&w.live);
    accounts_read(&w, "/api/accounts").await;
    let asked = sent_since(&w.live, n);
    assert!(
        asked.len() == 1 && asked[0].contains(MARGIN_ACCOUNT),
        "{asked:?}"
    );
    let (took, _) = opened("").await;
    assert!(
        took >= Duration::from_millis(2000) && took < Duration::from_millis(3000),
        "another account's look waits Webull's two seconds once: {took:?}"
    );
    let (s, v) = w.preview(sale(("qty", "1"))).await;
    assert_eq!(s, StatusCode::OK, "{v}");

    w.later(31);
    w.spy_quote(50.0, 49.99, 50.01, 1);
    tokio::time::sleep(Duration::from_millis(2100)).await;
    let b = balances_asked(&w.live);
    let (entered, release) = hold_next_balance(&w);
    let (s, v) = w.get_now("/api/accounts").await;
    assert_eq!(s, StatusCode::OK, "{v}");
    tokio::time::timeout(Duration::from_secs(10), entered)
        .await
        .expect("the reader asks a balance")
        .unwrap();
    let ((took, v), ()) = tokio::join!(opened(""), async {
        tokio::time::sleep(Duration::from_millis(300)).await;
        let _ = release.send(());
    });
    w.app.webull.money_reads_done().await;
    assert!(took < Duration::from_millis(1500), "{took:?}");
    assert_eq!(
        balances_asked(&w.live),
        b + 1,
        "only the reader's balance reached Webull"
    );
    assert_eq!(v["account"]["cash"], 1000.0, "{v}");
    let (s, v) = w.preview(sale(("qty", "1"))).await;
    assert_eq!(s, StatusCode::OK, "{v}");
}

// The page opened and Refresh pressed with six funded accounts: the first open reads all six, the
// next (31 s on, all over 30 s old) two more, then Webull's minute for the readers (eight) is used
// and the four left say so. The strip and Refresh pressed again add none. The ticket opened after
// reads its own balance and an opening buy previews, neither paced.
#[tokio::test]
async fn refresh_pressed_again_and_again_leaves_the_ticket_its_balance_room() {
    use webull::fake::MARGIN_ACCOUNT;
    let w = world();
    w.live_ready().await;
    w.live.set_cash(CASH_ACCOUNT, 1000.0);
    w.live.set_cash(MARGIN_ACCOUNT, 500.0);
    for k in 3..7 {
        w.live.add_account(&format!("SBXCASH000{k}"), "CASH", 100.0);
    }
    w.spy_quote(50.0, 49.99, 50.01, 1);
    for q in ["?account_id=SBXMRGN0002", ""] {
        let (s, v) = w.get(&format!("/api/webull/live/ticket{q}")).await;
        assert_eq!(s, StatusCode::OK, "{v}");
    }
    paced_live(&w);
    w.later(31);
    tokio::time::sleep(Duration::from_millis(2100)).await;
    let b = balances_asked(&w.live);
    accounts_read(&w, "/api/accounts?read=1").await;
    assert_eq!(balances_asked(&w.live) - b, 6, "every account at once");
    w.later(31);
    tokio::time::sleep(Duration::from_millis(2100)).await;
    accounts_read(&w, "/api/accounts?read=1").await;
    for _ in 0..3 {
        w.later(3);
        accounts_read(&w, "/api/accounts?read=1").await;
        accounts_read(&w, "/api/accounts").await;
    }
    assert_eq!(
        balances_asked(&w.live) - b,
        8,
        "eight reader balances a minute at most"
    );
    let v = accounts_read(&w, "/api/accounts").await;
    let minute_used = webull_cards(&v, true)
        .iter()
        .filter(|c| {
            c["problem"]
                .as_str()
                .is_some_and(|p| p.contains("not read: Webull's minute is used, Refresh"))
        })
        .count();
    assert_eq!(minute_used, 4, "{v}");
    assert!(
        webull_cards(&v, true).iter().all(|c| c["reading"] == false),
        "{v}"
    );
    tokio::time::sleep(Duration::from_millis(2100)).await;

    w.spy_quote(50.0, 49.99, 50.01, 1);
    let t = std::time::Instant::now();
    let (s, v) = w.get("/api/webull/live/ticket").await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert!(v["problem"].is_null(), "{v}");
    assert_eq!(v["account"]["cash"], 1000.0, "{v}");
    let (s, v) = w.preview(buy_limit("2", "50")).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert!(!v.to_string().contains("within 2 seconds"), "{v}");
    assert!(!v.to_string().contains("within 60 seconds"), "{v}");
    assert!(
        t.elapsed() < Duration::from_millis(3000),
        "{:?}",
        t.elapsed()
    );
}

// After a restart nothing lists Webull's accounts until something asks. Opening the Accounts page
// lists them itself (once), then reads every stock account's balance, the $0 one too, back to back
// at Webull's two-second pace, never the crypto account and never anything else. The first answer
// says it is reading; the cards fill in. Opened again within 30 s it shows those figures and asks
// nothing; past 30 s it reads them again. The ticket then opens as before.
#[tokio::test]
async fn opening_the_accounts_page_lists_and_reads_every_webull_account_at_once() {
    use webull::fake::MARGIN_ACCOUNT;
    let w = world();
    w.live.add_crypto_account(COIN_ACCT, 1_000.0);
    w.live_ready().await;
    w.live.set_cash(CASH_ACCOUNT, 1000.0);
    w.live.set_cash(MARGIN_ACCOUNT, 0.0);
    w.live.hold(CASH_ACCOUNT, "SPY", 3.0, 50.0);
    w.spy_quote(50.0, 49.99, 50.01, 1);
    paced_live(&w);
    let n = sent_count(&w.live);
    let t = std::time::Instant::now();
    let (s, v) = w.get_now("/api/accounts?read=1").await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let first = webull_cards(&v, true);
    assert_eq!(first.len(), 1, "{v}");
    assert_eq!(first[0]["reading"], true, "{v}");
    w.app.webull.money_reads_done().await;
    let took = t.elapsed();
    let asked = sent_since(&w.live, n);
    assert_eq!(asked.len(), 3, "{asked:?}");
    assert!(asked[0].contains("/trading/accounts/list"), "{asked:?}");
    assert!(only_balances(&asked[1..]), "{asked:?}");
    assert!(asked[1].contains(CASH_ACCOUNT), "{asked:?}");
    assert!(
        asked[2].contains(MARGIN_ACCOUNT),
        "the $0 one too: {asked:?}"
    );
    assert!(
        took >= Duration::from_millis(2000) && took < Duration::from_millis(6000),
        "back to back at Webull's pace: {took:?}"
    );
    let v = accounts_read(&w, "/api/accounts").await;
    for id in [CASH_ACCOUNT, MARGIN_ACCOUNT] {
        let c = card_of(&v, id);
        assert_eq!(c["read"], true, "{c}");
        assert_eq!(c["reading"], false, "{c}");
        assert!(c["problem"].is_null(), "{c}");
        assert!(
            c["figures"][0]["src"]
                .as_str()
                .unwrap()
                .contains("the Accounts page's open"),
            "{c}"
        );
    }
    assert_eq!(
        card_of(&v, MARGIN_ACCOUNT)["note"],
        "$0: read when opened",
        "{v}"
    );
    assert_eq!(card_of(&v, COIN_ACCT)["read"], false, "{v}");

    w.later(10);
    let n = sent_count(&w.live);
    accounts_read(&w, "/api/accounts?read=1").await;
    assert_eq!(
        sent_since(&w.live, n),
        Vec::<String>::new(),
        "read within 30 s: shown, not read again"
    );
    w.later(21);
    tokio::time::sleep(Duration::from_millis(2100)).await;
    let n = sent_count(&w.live);
    accounts_read(&w, "/api/accounts?read=1").await;
    let asked = sent_since(&w.live, n);
    assert_eq!(asked.len(), 2, "{asked:?}");
    assert!(only_balances(&asked), "{asked:?}");

    tokio::time::sleep(Duration::from_millis(2100)).await;
    w.spy_quote(50.0, 49.99, 50.01, 1);
    let (s, v) = w.get("/api/webull/live/ticket").await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert!(v["problem"].is_null(), "{v}");
    let (s, v) = w.preview(sale(("qty", "1"))).await;
    assert_eq!(s, StatusCode::OK, "{v}");
}

// Order rule A5: the ticket goes first. With the page's read of the first account held at Webull,
// the ticket opens on that account (taking that read as it lands) and its look runs on; the page
// asks nothing more, the two accounts left say "not read: ticket busy, Refresh" and stay asked.
// Once the ticket has been quiet 30 s the money reader reads them; one whose read fails stays
// asked and is read at its next turn.
#[tokio::test]
async fn a_ticket_that_starts_work_mid_read_goes_first_and_the_rest_say_not_read() {
    use webull::fake::MARGIN_ACCOUNT;
    const THIRD: &str = "SBXCASH0003";
    let w = world();
    w.live_ready().await;
    w.live.set_cash(CASH_ACCOUNT, 1000.0);
    w.live.set_cash(MARGIN_ACCOUNT, 500.0);
    w.live.add_account(THIRD, "CASH", 300.0);
    w.spy_quote(50.0, 49.99, 50.01, 1);
    let (s, v) = w.get("/api/webull/live/ticket").await;
    assert_eq!(s, StatusCode::OK, "{v}");
    paced_live(&w);
    w.later(31);
    w.spy_quote(50.0, 49.99, 50.01, 1);
    tokio::time::sleep(Duration::from_millis(2100)).await;
    let b = balances_asked(&w.live);
    let (entered, release) = hold_next_balance(&w);
    let (s, v) = w.get_now("/api/accounts?read=1").await;
    assert_eq!(s, StatusCode::OK, "{v}");
    tokio::time::timeout(Duration::from_secs(10), entered)
        .await
        .expect("the page reads a balance")
        .unwrap();
    *w.live_peek.delay.lock().unwrap() =
        Some((webull::Call::OpenOrders, Duration::from_millis(3000)));
    let ((s, v), ()) = tokio::join!(w.get("/api/webull/live/ticket"), async {
        tokio::time::sleep(Duration::from_millis(300)).await;
        let _ = release.send(());
    });
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["account"]["cash"], 1000.0, "{v}");
    *w.live_peek.delay.lock().unwrap() = None;
    w.app.webull.money_reads_done().await;
    assert_eq!(
        balances_asked(&w.live) - b,
        1,
        "the page's one read, which the look took"
    );
    let v = accounts_read(&w, "/api/accounts").await;
    for id in [MARGIN_ACCOUNT, THIRD] {
        let c = card_of(&v, id);
        assert_eq!(c["reading"], false, "{c}");
        assert!(
            c["problem"]
                .as_str()
                .unwrap()
                .starts_with("not read: ticket busy, Refresh"),
            "{c}"
        );
    }
    assert!(card_of(&v, CASH_ACCOUNT)["problem"].is_null(), "{v}");

    w.later(31);
    tokio::time::sleep(Duration::from_millis(2100)).await;
    *w.live_peek.fail_once.lock().unwrap() = Some(webull::Call::Balance);
    let n = sent_count(&w.live);
    accounts_read(&w, "/api/accounts").await;
    let failed = sent_since(&w.live, n);
    assert!(failed.is_empty() || only_balances(&failed), "{failed:?}");
    tokio::time::sleep(Duration::from_millis(2100)).await;
    accounts_read(&w, "/api/accounts").await;
    tokio::time::sleep(Duration::from_millis(2100)).await;
    let v = accounts_read(&w, "/api/accounts").await;
    let still: Vec<Value> = [MARGIN_ACCOUNT, THIRD]
        .iter()
        .map(|id| card_of(&v, id))
        .filter(|c| {
            c["problem"]
                .as_str()
                .is_some_and(|p| p.contains("ticket busy"))
        })
        .collect();
    assert_eq!(still.len(), 1, "one read, one failed and still asked: {v}");
    let left = still[0]["key"].as_str().unwrap().to_string();
    w.later(60);
    tokio::time::sleep(Duration::from_millis(2100)).await;
    let n = sent_count(&w.live);
    accounts_read(&w, "/api/accounts").await;
    let asked = sent_since(&w.live, n);
    assert_eq!(asked.len(), 1, "{asked:?}");
    assert!(
        left.ends_with(asked[0].split("account_id=").nth(1).unwrap_or("?")),
        "the asked one first: {asked:?} {left}"
    );
    let v = accounts_read(&w, "/api/accounts").await;
    for id in [MARGIN_ACCOUNT, THIRD] {
        assert!(card_of(&v, id)["problem"].is_null(), "{v}");
    }
}

// The money reader stays quiet 30 s after a Send and after a Cancel, though each takes its
// account's look away: before, an empty list of looks let it read at once.
#[tokio::test]
async fn the_webull_money_reader_stays_quiet_30_s_after_a_send_or_a_cancel() {
    use webull::fake::MARGIN_ACCOUNT;
    let w = world();
    w.live_ready().await;
    w.live.set_cash(CASH_ACCOUNT, 1000.0);
    w.live.set_cash(MARGIN_ACCOUNT, 500.0);
    w.spy_quote(50.0, 49.99, 50.01, 1);
    let (s, v) = w.get("/api/webull/live/ticket").await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let r = w.held(buy_limit("1", "50")).await;
    let (s, v) = w.confirm_send(&r).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["status"], "sent", "{v}");
    let b = balances_asked(&w.live);
    accounts_read(&w, "/api/accounts").await;
    w.later(29);
    accounts_read(&w, "/api/accounts").await;
    assert_eq!(balances_asked(&w.live), b, "quiet for 30 s after the Send");
    w.later(1);
    accounts_read(&w, "/api/accounts").await;
    assert_eq!(balances_asked(&w.live), b + 1, "then read");

    let (s, v) = w
        .post(
            "/api/webull/live/cancel",
            json!({"id": w.live_row(&r)["id"]}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let b = balances_asked(&w.live);
    accounts_read(&w, "/api/accounts").await;
    w.later(29);
    accounts_read(&w, "/api/accounts").await;
    assert_eq!(
        balances_asked(&w.live),
        b,
        "quiet for 30 s after the Cancel"
    );
    w.later(1);
    accounts_read(&w, "/api/accounts").await;
    assert_eq!(balances_asked(&w.live), b + 1, "then read");
}

// A ticket look that takes the money reader's balance shows it on the card as the reader's, at the
// time the reader asked, with the look's positions at the look's time.
#[tokio::test]
async fn a_card_whose_look_took_the_readers_balance_says_so_at_the_readers_time() {
    let w = world();
    w.live_ready().await;
    w.live.set_cash(CASH_ACCOUNT, 1000.0);
    w.spy_quote(50.0, 49.99, 50.01, 1);
    let (s, v) = w.get("/api/webull/live/ticket").await;
    assert_eq!(s, StatusCode::OK, "{v}");
    w.later(31);
    let n = sent_count(&w.live);
    accounts_read(&w, "/api/accounts").await;
    let asked = sent_since(&w.live, n);
    assert!(
        asked.len() == 1 && asked[0].contains(CASH_ACCOUNT),
        "{asked:?}"
    );
    w.later(1);
    w.spy_quote(50.0, 49.99, 50.01, 1);
    let b = balances_asked(&w.live);
    let (s, v) = w.get("/api/webull/live/ticket").await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(
        balances_asked(&w.live),
        b,
        "the look took the reader's balance"
    );
    let (_, v) = w.get("/api/accounts").await;
    let c = card_of(&v, CASH_ACCOUNT);
    assert!(
        c["figures"][0]["src"]
            .as_str()
            .unwrap()
            .contains("money reader"),
        "{c}"
    );
    assert_eq!(c["age_s"], 1, "{c}");
    assert_eq!(c["positions_age_s"], 0, "{c}");
}

fn two_accounts(w: &World) {
    use webull::fake::MARGIN_ACCOUNT;
    w.live.set_cash(CASH_ACCOUNT, 1000.0);
    w.live.set_cash(MARGIN_ACCOUNT, 500.0);
    w.live.hold(CASH_ACCOUNT, "SPY", 3.0, 50.0);
    w.live.hold(MARGIN_ACCOUNT, "SPY", 2.0, 50.0);
    w.spy_quote(50.0, 49.99, 50.01, 1);
}

fn sale_in(account: &str) -> Value {
    let mut b = sale(("qty", "1"));
    b["account_id"] = json!(account);
    b
}

// Two sales alike but for their account each show, on that account's card, the row number that
// their own Cancel takes.
#[tokio::test]
async fn each_accounts_card_gives_its_working_order_that_accounts_row_number() {
    use webull::fake::MARGIN_ACCOUNT;
    let w = world();
    w.live_ready().await;
    two_accounts(&w);
    let mut rows = vec![];
    for a in [CASH_ACCOUNT, MARGIN_ACCOUNT] {
        let r = w.held(sale_in(a)).await;
        let (s, v) = w.confirm_send(&r).await;
        assert_eq!(s, StatusCode::OK, "{v}");
        assert_eq!(v["status"], "sent", "{v}");
        rows.push(w.live_row(&r)["id"].clone());
        w.later(11);
        w.spy_quote(50.0, 49.99, 50.01, 1);
        w.get(&format!("/api/webull/live/ticket?account_id={a}"))
            .await;
    }
    let v = accounts_read(&w, "/api/accounts").await;
    for (a, id) in [CASH_ACCOUNT, MARGIN_ACCOUNT].iter().zip(&rows) {
        let c = card_of(&v, a);
        assert_eq!(c["working"].as_array().unwrap().len(), 1, "{c}");
        assert_eq!(c["working"][0]["id"], *id, "{c}");
    }
}

fn calls_to(asked: &[String], path: &str) -> usize {
    asked.iter().filter(|a| a.contains(path)).count()
}

const SLACK: Duration = Duration::from_millis(1000);

// An exit's Preview, then its Send, each sent over the API with no look, in a world with no page.
async fn exit_alone() -> (Duration, Duration) {
    use webull::fake::MARGIN_ACCOUNT;
    let w = world();
    w.live_ready().await;
    two_accounts(&w);
    paced_live(&w);
    let t = std::time::Instant::now();
    let r = w.held(sale_in(MARGIN_ACCOUNT)).await;
    let preview = t.elapsed();
    tokio::time::sleep(Duration::from_millis(2100)).await;
    let t = std::time::Instant::now();
    let (s, v) = w.confirm_send(&r).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["status"], "sent", "{v}");
    (preview, t.elapsed())
}

// Order rule A5, on the server, with no browser and no look: opening Accounts after a restart lists
// the accounts once, keeps that list for the ticket, and reads only balances, never working orders
// or positions. An exit's Preview sent while the page's balance read is held at Webull, and its
// Send sent while the next open's balance read is held there, each take no Webull wait more than
// the same Preview and Send with no page. Each is timed from the page's open with nothing between.
#[tokio::test]
async fn an_exit_sent_over_the_api_as_the_page_opens_waits_for_nothing() {
    use webull::fake::MARGIN_ACCOUNT;
    let (preview_alone, send_alone) = exit_alone().await;
    let w = world();
    w.live_ready().await;
    two_accounts(&w);
    paced_live(&w);

    let n = sent_count(&w.live);
    let (entered, release) = hold_next_balance(&w);
    let t0 = std::time::Instant::now();
    let (s, v) = w.get_now("/api/accounts?read=1").await;
    assert_eq!(s, StatusCode::OK, "{v}");
    tokio::time::timeout(Duration::from_secs(10), entered)
        .await
        .expect("the page asks a balance")
        .unwrap();
    let r = w.held(sale_in(MARGIN_ACCOUNT)).await;
    let preview = t0.elapsed();
    let _ = release.send(());
    w.app.webull.money_reads_done().await;
    assert!(
        preview < preview_alone + SLACK,
        "exit Preview {preview:?} from the page's open, {preview_alone:?} with no page"
    );

    // The exit's own two seconds since its Preview's reads, before the clock starts again.
    tokio::time::sleep(Duration::from_millis(2100)).await;
    w.later(31);
    w.spy_quote(50.0, 49.99, 50.01, 1);
    let (entered, release) = hold_next_balance(&w);
    let t0 = std::time::Instant::now();
    let (s, v) = w.get_now("/api/accounts?read=1").await;
    assert_eq!(s, StatusCode::OK, "{v}");
    tokio::time::timeout(Duration::from_secs(10), entered)
        .await
        .expect("the page asks a balance again")
        .unwrap();
    let (s, v) = w.confirm_send(&r).await;
    let send = t0.elapsed();
    let _ = release.send(());
    w.app.webull.money_reads_done().await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["status"], "sent", "{v}");
    assert!(
        send < send_alone + SLACK,
        "exit Send {send:?} from the page's open, {send_alone:?} with no page"
    );

    let asked = sent_since(&w.live, n);
    assert_eq!(
        calls_to(&asked, "/trading/accounts/list"),
        1,
        "listed once, by the page: {asked:?}"
    );
    assert_eq!(
        calls_to(&asked, "/trading/orders/open-orders/list"),
        2,
        "the exit's own two checks only: {asked:?}"
    );
    assert_eq!(
        calls_to(&asked, "/trading/assets/positions/list"),
        2,
        "the exit's own two checks only: {asked:?}"
    );
    assert_eq!(w.places(&w.live), 1);
}

// Order rule A5: a ticket opened on the account the page's open read last takes that balance and
// reads its working orders and positions at once, since the page asked none. Timed from the
// page's open with nothing between; it takes no wait more than the same look with no page.
#[tokio::test]
async fn a_ticket_opened_on_the_account_the_page_just_read_waits_for_nothing() {
    use webull::fake::MARGIN_ACCOUNT;
    let w = world();
    w.live_ready().await;
    two_accounts(&w);
    paced_live(&w);
    let path = format!("/api/webull/live/ticket?account_id={MARGIN_ACCOUNT}");
    let t = std::time::Instant::now();
    let (s, v) = w.get(&path).await;
    let alone = t.elapsed();
    assert_eq!(s, StatusCode::OK, "{v}");
    assert!(v["problem"].is_null(), "{v}");
    w.later(31);
    w.spy_quote(50.0, 49.99, 50.01, 1);
    // The first look's own two seconds, before the clock starts.
    tokio::time::sleep(Duration::from_millis(2100)).await;

    let n = sent_count(&w.live);
    let t0 = std::time::Instant::now();
    accounts_read(&w, "/api/accounts?read=1").await;
    let asked = sent_since(&w.live, n);
    assert!(
        asked.len() == 2 && only_balances(&asked) && asked[1].contains(MARGIN_ACCOUNT),
        "{asked:?}"
    );
    let b = balances_asked(&w.live);
    let t = std::time::Instant::now();
    let (s, v) = w.get(&path).await;
    let look = t.elapsed();
    let from_open = t0.elapsed();
    assert_eq!(s, StatusCode::OK, "{v}");
    assert!(v["problem"].is_null(), "{v}");
    assert_eq!(balances_asked(&w.live), b, "the page's balance taken");
    assert!(
        look < alone + SLACK,
        "the look {look:?} ({from_open:?} from the page's open), {alone:?} with no page"
    );
}

const OTHER_3: &str = "SBXOTHR0003";
const OTHER_4: &str = "SBXOTHR0004";

/// Four funded stock accounts, read by the page in this order: CASH, MARGIN, OTHER_3, OTHER_4.
fn four_accounts(w: &World) {
    two_accounts(w);
    for id in [OTHER_3, OTHER_4] {
        w.live.add_account(id, "MARGIN", 300.0);
        w.live.hold(id, "SPY", 1.0, 50.0);
    }
}

fn ticket_of(id: &str) -> String {
    format!("/api/webull/live/ticket?account_id={id}")
}

/// A ticket's look with no page, in a fresh world: the control each look below is held to.
async fn look_alone(id: &str) -> Duration {
    let w = world();
    w.live_ready().await;
    four_accounts(&w);
    paced_live(&w);
    let (s, v) = w.get(&ticket_of(CASH_OF)).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    w.later(31);
    w.spy_quote(50.0, 49.99, 50.01, 1);
    tokio::time::sleep(Duration::from_millis(2100)).await;
    let t = std::time::Instant::now();
    let (s, v) = w.get(&ticket_of(id)).await;
    let alone = t.elapsed();
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["whole"], true, "{v}");
    alone
}

const CASH_OF: &str = webull::fake::CASH_ACCOUNT;

/// A ticket's look timed from the page's open `t0`, with nothing between: when it was asked and
/// how long it took, both from `t0`.
async fn look_from(w: &World, t0: std::time::Instant, id: &str) -> (Duration, Duration, Value) {
    let asked_at = t0.elapsed();
    let (s, v) = w.get(&ticket_of(id)).await;
    let done = t0.elapsed();
    assert_eq!(s, StatusCode::OK, "{v}");
    (asked_at, done - asked_at, v)
}

// Order rule A5, the look opened to sell: with four accounts, a ticket opened on the account the
// page read first (while the page's read of the second is held at Webull), on the last one read
// and on one between, each past Webull's two seconds since its read, takes that read (under 30
// seconds old, a builder default) and asks Webull no balance, so it waits for nothing. The view
// says whose read it is and when. A read over 30 seconds old is not taken: the look reads its own.
// Every step is timed from the page's open, with nothing untimed between.
#[tokio::test]
async fn a_ticket_opened_on_any_account_the_page_read_waits_for_nothing() {
    use webull::fake::MARGIN_ACCOUNT;
    let alone = look_alone(OTHER_4).await;
    let w = world();
    w.live_ready().await;
    four_accounts(&w);
    paced_live(&w);
    let (s, v) = w.get(&ticket_of(CASH_OF)).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    w.later(31);
    w.spy_quote(50.0, 49.99, 50.01, 1);
    tokio::time::sleep(Duration::from_millis(2100)).await;

    let b = balances_asked(&w.live);
    let (entered, release) = hold_next_balance(&w);
    let t0 = std::time::Instant::now();
    let (s, v) = w.get_now("/api/accounts?read=1").await;
    assert_eq!(s, StatusCode::OK, "{v}");
    tokio::time::timeout(Duration::from_secs(10), entered)
        .await
        .expect("the page asks CASH's balance")
        .unwrap();
    let (entered, release_margin) = hold_next_balance(&w);
    let _ = release.send(());
    tokio::time::timeout(Duration::from_secs(10), entered)
        .await
        .expect("the page asks MARGIN's balance")
        .unwrap();
    // CASH's read is past Webull's two seconds by the program's clock; MARGIN's is held at Webull.
    w.later(4);
    let (at, look, v) = look_from(&w, t0, CASH_OF).await;
    assert_eq!(v["whole"], true, "{v}");
    // CASH's by the page; MARGIN's, held at Webull, is logged once answered.
    assert_eq!(
        balances_asked(&w.live),
        b + 1,
        "CASH's look took the page's read"
    );
    let src = v["account"]["src"].as_str().unwrap();
    assert!(
        src.contains("the Accounts page's open") && src.contains("read it at"),
        "{src}"
    );
    assert!(
        look < alone + SLACK,
        "CASH's look took {look:?}, asked {at:?} after the page's open; {alone:?} with no page"
    );
    let _ = release_margin.send(());
    w.app.webull.money_reads_done().await;
    assert_eq!(balances_asked(&w.live), b + 4, "the page read all four");

    w.later(3);
    for (k, id) in [OTHER_4, MARGIN_ACCOUNT].into_iter().enumerate() {
        if k > 0 {
            // The look before's own two seconds for its working orders and positions.
            tokio::time::sleep(Duration::from_millis(2100)).await;
        }
        let (at, look, v) = look_from(&w, t0, id).await;
        assert_eq!(v["whole"], true, "{v}");
        assert!(
            look < alone + SLACK,
            "{id}'s look took {look:?}, asked {at:?} after the page's open; {alone:?} with no page"
        );
    }
    assert_eq!(balances_asked(&w.live), b + 4, "no look asked a balance");

    w.later(31);
    let (_, _, v) = look_from(&w, t0, OTHER_3).await;
    assert_eq!(v["whole"], true, "{v}");
    assert_eq!(
        balances_asked(&w.live),
        b + 5,
        "a read over 30 s old is not taken"
    );
    assert!(
        v["account"]["src"]
            .as_str()
            .unwrap()
            .contains("read at most every 10 seconds"),
        "{v}"
    );
    let (_, v) = w.get("/api/accounts").await;
    let c = card_of(&v, CASH_OF);
    assert!(
        c["figures"][0]["src"]
            .as_str()
            .unwrap()
            .contains("the Accounts page's open"),
        "{c}"
    );
}

// A look after a Send in the mode does not take a balance read before it: buying power moved.
#[tokio::test]
async fn a_look_after_a_send_reads_its_own_balance() {
    use webull::fake::MARGIN_ACCOUNT;
    let w = world();
    w.live_ready().await;
    four_accounts(&w);
    paced_live(&w);
    let (s, v) = w.get(&ticket_of(CASH_OF)).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    w.later(31);
    w.spy_quote(50.0, 49.99, 50.01, 1);
    tokio::time::sleep(Duration::from_millis(2100)).await;
    accounts_read(&w, "/api/accounts?read=1").await;
    let r = w.held(sale_in(MARGIN_ACCOUNT)).await;
    tokio::time::sleep(Duration::from_millis(2100)).await;
    let (s, v) = w.confirm_send(&r).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["status"], "sent", "{v}");
    w.later(3);
    let b = balances_asked(&w.live);
    let (s, v) = w.get(&ticket_of(OTHER_3)).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["whole"], true, "{v}");
    assert_eq!(balances_asked(&w.live), b + 1, "read again after the Send");
}

// Order rule A5, a ticket opened while the page's open is still reading, on an account it has not
// read yet. Webull paces Balance two seconds apart per mode, not per account, so the look's own
// balance waits at most what is left of the one gap since the page's last read; the page asks
// nothing after the look starts (it yields: the accounts left say ticket busy, and the reader
// takes them later). Its working orders and positions wait for nothing. Timed from the page's open.
#[tokio::test]
async fn a_ticket_opened_during_the_page_s_reads_on_an_account_not_read_yet_waits_one_gap_at_most()
{
    use webull::fake::MARGIN_ACCOUNT;
    let alone = look_alone(OTHER_4).await;
    let w = world();
    w.live_ready().await;
    four_accounts(&w);
    paced_live(&w);
    let (s, v) = w.get(&ticket_of(CASH_OF)).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    w.later(31);
    w.spy_quote(50.0, 49.99, 50.01, 1);
    tokio::time::sleep(Duration::from_millis(2100)).await;

    let n = sent_count(&w.live);
    let (entered, release) = hold_next_balance(&w);
    let t0 = std::time::Instant::now();
    let (s, v) = w.get_now("/api/accounts?read=1").await;
    assert_eq!(s, StatusCode::OK, "{v}");
    tokio::time::timeout(Duration::from_secs(10), entered)
        .await
        .expect("the page asks CASH's balance")
        .unwrap();
    let _ = release.send(());
    let (at, look, v) = look_from(&w, t0, OTHER_4).await;
    assert_eq!(v["whole"], true, "{v}");
    w.app.webull.money_reads_done().await;
    let asked = sent_since(&w.live, n);
    let balances: Vec<&String> = asked
        .iter()
        .filter(|a| a.contains("/balances/get"))
        .collect();
    assert!(
        balances.len() == 2 && balances[0].contains(CASH_OF) && balances[1].contains(OTHER_4),
        "the page read CASH, the look OTHER_4, nothing after: {asked:?}"
    );
    assert_eq!(calls_to(&asked, "/open-orders/list"), 1, "{asked:?}");
    assert_eq!(calls_to(&asked, "/positions/list"), 1, "{asked:?}");
    assert!(
        look < alone + Duration::from_millis(2050) + SLACK,
        "the look took {look:?}, asked {at:?} after the page's open; {alone:?} with no page"
    );
    let (_, v) = w.get("/api/accounts").await;
    for id in [MARGIN_ACCOUNT, OTHER_3] {
        let c = card_of(&v, id);
        assert!(
            c["problem"].as_str().unwrap().contains("ticket busy"),
            "{c}"
        );
    }
}

// Webull's minute of Balance: two views look at CASH and MARGIN all minute (twelve of the fifteen)
// and Accounts opens with four other accounts. The page counts the ticket's calls from the shared
// pace and keeps room for the views' looks still to come, so both views' next looks read whole.
#[tokio::test]
async fn two_views_keep_their_looks_when_the_page_opens_on_four_other_accounts() {
    use webull::fake::MARGIN_ACCOUNT;
    let w = world();
    w.live_ready().await;
    four_accounts(&w);
    for id in ["SBXOTHR0005", "SBXOTHR0006"] {
        w.live.add_account(id, "MARGIN", 300.0);
    }
    let pace = paced_live(&w);
    for (k, id) in [CASH_OF, MARGIN_ACCOUNT].iter().enumerate() {
        if k > 0 {
            tokio::time::sleep(Duration::from_millis(2100)).await;
        }
        let (s, v) = w.get(&ticket_of(id)).await;
        assert_eq!(s, StatusCode::OK, "{v}");
        assert_eq!(v["whole"], true, "{v}");
    }
    pace.main_used(
        webull::Mode::Live,
        webull::Call::Balance,
        10,
        Duration::from_secs(3),
    );
    tokio::time::sleep(Duration::from_millis(2100)).await;

    let n = sent_count(&w.live);
    let v = accounts_read(&w, "/api/accounts?read=1").await;
    let asked = sent_since(&w.live, n);
    assert_eq!(calls_to(&asked, "/balances/get"), 0, "{asked:?}");
    let (_, v2) = w.get("/api/accounts").await;
    for id in [OTHER_3, OTHER_4] {
        let c = card_of(&v2, id);
        assert!(
            c["problem"]
                .as_str()
                .unwrap()
                .contains("kept for the ticket"),
            "{c} {v}"
        );
    }
    w.later(11);
    for (k, id) in [CASH_OF, MARGIN_ACCOUNT].iter().enumerate() {
        if k > 0 {
            tokio::time::sleep(Duration::from_millis(2100)).await;
        }
        let (s, v) = w.get(&ticket_of(id)).await;
        assert_eq!(s, StatusCode::OK, "{v}");
        assert_eq!(v["whole"], true, "{id}'s look read whole: {v}");
        assert!(v["problem"].is_null(), "{v}");
    }
}

// A card whose look read the working orders but not the positions shows the orders at the look's
// time and says the positions were not read, never "read by the ticket only".
#[tokio::test]
async fn a_card_whose_look_read_orders_but_not_positions_says_so() {
    let w = world();
    w.live_ready().await;
    two_accounts(&w);
    w.live.lose(webull::Call::Positions, "positions down");
    let (s, v) = w.get(&ticket_of(CASH_OF)).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    w.later(5);
    let (_, v) = w.get("/api/accounts").await;
    let c = card_of(&v, CASH_OF);
    assert_eq!(c["working_read"], true, "{c}");
    assert_eq!(c["working_age_s"], 5, "{c}");
    assert_eq!(c["positions_read"], false, "{c}");
    assert!(c["held_why"].is_null(), "{c}");
    assert!(
        c["positions_src"]
            .as_str()
            .unwrap()
            .contains("not read by the ticket's last look, at"),
        "{c}"
    );
    let why = c["problem"].as_str().unwrap();
    assert!(why.contains("positions"), "{c}");
}

// Order rule A5 within Webull's minute: two day-trade tiles on two accounts look all minute (twelve
// of each of the minute's fifteen working-orders and positions reads), and Accounts opens. The
// page takes none of them, so an exit's Preview and Send there still find room.
#[tokio::test]
async fn two_tiles_and_the_page_leave_an_exit_its_room_in_webull_s_minute() {
    use webull::fake::MARGIN_ACCOUNT;
    let w = world();
    w.live_ready().await;
    two_accounts(&w);
    let pace = paced_live(&w);
    for (k, id) in [CASH_ACCOUNT, MARGIN_ACCOUNT].iter().enumerate() {
        if k > 0 {
            tokio::time::sleep(Duration::from_millis(2100)).await;
        }
        let (s, v) = w
            .get(&format!("/api/webull/live/ticket?account_id={id}"))
            .await;
        assert_eq!(s, StatusCode::OK, "{v}");
    }
    for call in [
        webull::Call::OpenOrders,
        webull::Call::Positions,
        webull::Call::Balance,
    ] {
        pace.main_used(webull::Mode::Live, call, 10, Duration::from_secs(3));
    }
    w.later(31);
    w.spy_quote(50.0, 49.99, 50.01, 1);
    tokio::time::sleep(Duration::from_millis(2100)).await;

    let n = sent_count(&w.live);
    accounts_read(&w, "/api/accounts?read=1").await;
    let asked = sent_since(&w.live, n);
    assert!(
        asked.len() == 2 && only_balances(&asked),
        "the page reads balances only: {asked:?}"
    );
    let r = w.held(sale_in(MARGIN_ACCOUNT)).await;
    tokio::time::sleep(Duration::from_millis(2100)).await;
    let (s, v) = w.confirm_send(&r).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["status"], "sent", "{v}");
    assert_eq!(w.places(&w.live), 1);
}

/// The stops read Webull by the same way as this page's quotes, which serves a price kept for two
/// seconds.
#[tokio::test]
async fn a_look_that_is_no_stops_leaves_no_older_price_to_them() {
    let w = world();
    w.set_up().await;
    w.approve(15 * 86_400).await;
    w.snapshot_aged("ABCD", (5.0, 0), (5.0, 5.01, 0));
    let looks = w.app.stock_looks(&["ABCD".to_string()]).await;
    assert_eq!(looks["ABCD"].bid.as_deref(), Some("5.00"), "{looks:?}");
    let ms = w.now().timestamp_millis();
    w.live.quote("ABCD", 4.5, 4.5, 4.51, ms);
    let (s, v) = w.get("/api/webull/quotes?symbols=ABCD").await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let bid = v["quotes"][0]["bid"].to_string();
    assert!(bid.contains("4.5"), "{v}");
}

#[tokio::test]
async fn webull_bars_and_quotes_fall_back_without_overnight_when_night_trading_is_unsubscribed() {
    let w = world();
    w.set_up().await;
    w.approve(15 * 86_400).await;
    w.live.deny_overnight(true);
    w.live.quote("WIMI", 2.37, 2.36, 2.38, 1_765_000_000_000);

    let (s, v) = w
        .get("/api/market/bars?symbol=WIMI&source=webull&size=1m&span=1%20D&ext=1")
        .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert!(v["problem"].is_null(), "{v}");
    assert_eq!(v["bars"].as_array().unwrap().len(), 3, "{v}");
    let src = v["src"].as_str().unwrap();
    assert!(src.contains("pre-market, regular and after hours"), "{src}");
    let bar_bodies: Vec<String> = w
        .live
        .sent
        .lock()
        .unwrap()
        .iter()
        .filter(|req| req.url.contains("/market-data/stocks/bars/list"))
        .filter_map(|req| req.body.clone())
        .collect();
    assert_eq!(bar_bodies.len(), 2, "{bar_bodies:?}");
    assert!(bar_bodies[0].contains("PRE,RTH,ATH,OVN"), "{bar_bodies:?}");
    assert!(!bar_bodies[1].contains("OVN"), "{bar_bodies:?}");
    assert!(bar_bodies[1].contains("PRE,RTH,ATH"), "{bar_bodies:?}");

    let n = sent_count(&w.live);
    let (s, qv) = w.get("/api/webull/quotes?symbols=WIMI").await;
    assert_eq!(s, StatusCode::OK, "{qv}");
    assert_eq!(qv["quotes"].as_array().unwrap().len(), 1, "{qv}");
    assert_eq!(qv["quotes"][0]["symbol"], "WIMI", "{qv}");
    let snap_urls: Vec<String> = sent_since(&w.live, n)
        .into_iter()
        .filter(|req| req.contains("/market-data/stocks/snapshots/list"))
        .collect();
    assert_eq!(snap_urls.len(), 1, "{snap_urls:?}");
    assert!(
        snap_urls[0].contains("overnight_required=false"),
        "{snap_urls:?}"
    );

    let w2 = world();
    w2.set_up().await;
    w2.approve(15 * 86_400).await;
    w2.live.deny_overnight(true);
    w2.live.quote("WIMI", 2.37, 2.36, 2.38, 1_765_000_000_000);

    let (s, qv2) = w2.get("/api/webull/quotes?symbols=WIMI").await;
    assert_eq!(s, StatusCode::OK, "{qv2}");
    assert_eq!(qv2["quotes"].as_array().unwrap().len(), 1, "{qv2}");
    let snap_urls2: Vec<String> = w2
        .live
        .sent
        .lock()
        .unwrap()
        .iter()
        .filter(|req| req.url.contains("/market-data/stocks/snapshots/list"))
        .map(|req| req.url.clone())
        .collect();
    assert_eq!(snap_urls2.len(), 2, "{snap_urls2:?}");
    assert!(
        snap_urls2[0].contains("overnight_required=true"),
        "{snap_urls2:?}"
    );
    assert!(
        snap_urls2[1].contains("overnight_required=false"),
        "{snap_urls2:?}"
    );

    let n2 = sent_count(&w2.live);
    let (s, v2) = w2
        .get("/api/market/bars?symbol=WIMI&source=webull&size=1m&span=1%20D&ext=1")
        .await;
    assert_eq!(s, StatusCode::OK, "{v2}");
    assert!(v2["problem"].is_null(), "{v2}");
    assert_eq!(v2["bars"].as_array().unwrap().len(), 3, "{v2}");
    let bar_bodies2: Vec<String> = w2.live.sent.lock().unwrap()[n2..]
        .iter()
        .filter(|req| req.url.contains("/market-data/stocks/bars/list"))
        .filter_map(|req| req.body.clone())
        .collect();
    assert_eq!(bar_bodies2.len(), 1, "{bar_bodies2:?}");
    assert!(!bar_bodies2[0].contains("OVN"), "{bar_bodies2:?}");
    assert!(bar_bodies2[0].contains("PRE,RTH,ATH"), "{bar_bodies2:?}");
}

#[tokio::test]
async fn webull_ticks_and_quotes_surface_session_timestamps_and_fall_back_from_overnight() {
    struct MarketStub {
        tick_urls: Mutex<Vec<String>>,
    }
    impl webull::Transport for MarketStub {
        fn call(
            &self,
            req: &webull::Req,
            _headers: &webull::Headers,
        ) -> Result<webull::Resp, webull::Fail> {
            let body = match req.call {
                webull::Call::StockTicks => {
                    self.tick_urls.lock().unwrap().push(req.url());
                    if req
                        .query
                        .iter()
                        .any(|(k, v)| *k == "trading_sessions" && v.contains("OVN"))
                    {
                        return Ok(webull::Resp {
                            status: 403,
                            body: json!({
                                "error_code": "MARKET_DATA_NOT_SUBSCRIBED",
                                "message": "Insufficient permission, please subscribe to NIGHT TRADING STOCK QUOTES"
                            })
                            .to_string(),
                        });
                    }
                    json!([
                        {"time": 1_765_000_005_000_i64, "price": "10.55", "volume": "30", "side": "B", "trading_session": "ATH"},
                        {"time": 1_765_000_005_000_i64, "price": "10.50", "volume": "25", "side": "B", "trading_session": "ATH"},
                        {"time": 1_765_000_001_000_i64, "price": "10.40", "volume": "15", "side": "S", "trading_session": "PRE"}
                    ])
                    .to_string()
                }
                webull::Call::StockSnapshots => json!([{
                    "symbol": "AAPL",
                    "price": "185.10",
                    "bid": "185.00",
                    "ask": "185.20",
                    "pre_close": "184.00",
                    "last_trade_time": 1_765_000_000_000_i64,
                    "extend_hour_last_price": "186.25",
                    "extend_hour_last_trade_time": 1_765_000_010_000_i64,
                    "ovn_price": "186.50",
                    "ovn_last_trade_time": 1_765_000_020_000_i64,
                    "quote_time": 1_765_000_030_000_i64
                }])
                .to_string(),
                _ => json!({}).to_string(),
            };
            Ok(webull::Resp { status: 200, body })
        }
    }

    let w = world();
    let (unauth_s, _) = w
        .call("GET", "/api/webull/ticks?symbol=AAPL", None, false)
        .await;
    assert_eq!(unauth_s, StatusCode::UNAUTHORIZED);

    w.set_up().await;
    w.approve(15 * 86_400).await;
    let (bad_s, _) = w.get("/api/webull/ticks?symbol=BAD!").await;
    assert_eq!(bad_s, StatusCode::BAD_REQUEST);

    let stub = Arc::new(MarketStub {
        tick_urls: Mutex::new(Vec::new()),
    });
    let stub_ref = stub.clone();
    w.app.webull.use_live_client(Arc::new(move |k| {
        webull::Client::with_mode(webull::Mode::Live, k, stub_ref.clone())
    }));

    let (s, tv) = w.get("/api/webull/ticks?symbol=AAPL&count=100").await;
    assert_eq!(s, StatusCode::OK, "{tv}");
    assert!(tv["problem"].is_null(), "{tv}");
    let ticks = tv["ticks"].as_array().unwrap();
    assert_eq!(ticks.len(), 3, "{tv}");
    assert_eq!(ticks[0]["time_ms"], 1_765_000_001_000_i64);
    assert_eq!(ticks[0]["price"], 10.4);
    assert_eq!(ticks[0]["volume"], 15.0);
    assert_eq!(ticks[1]["time_ms"], 1_765_000_005_000_i64);
    assert_eq!(ticks[1]["price"], 10.5);
    assert_eq!(ticks[1]["volume"], 25.0);
    assert_eq!(ticks[2]["time_ms"], 1_765_000_005_000_i64);
    assert_eq!(ticks[2]["price"], 10.55);
    assert_eq!(ticks[2]["volume"], 30.0);

    {
        let urls = stub.tick_urls.lock().unwrap();
        assert_eq!(urls.len(), 2, "{urls:?}");
        assert!(urls[0].contains("OVN"), "{urls:?}");
        assert!(!urls[1].contains("OVN"), "{urls:?}");
        assert!(
            urls[1].contains("PRE%2CRTH%2CATH") || urls[1].contains("PRE,RTH,ATH"),
            "{urls:?}"
        );
    }

    // Second tick request reuses cached OVN denial immediately without extra OVN request.
    let (s2, tv2) = w.get("/api/webull/ticks?symbol=MSFT&count=100").await;
    assert_eq!(s2, StatusCode::OK, "{tv2}");
    assert_eq!(stub.tick_urls.lock().unwrap().len(), 3);
    assert!(!stub.tick_urls.lock().unwrap()[2].contains("OVN"));

    let (qs, qv) = w.get("/api/webull/quotes?symbols=AAPL").await;
    assert_eq!(qs, StatusCode::OK, "{qv}");
    let q0 = &qv["quotes"][0];
    assert_eq!(q0["last_trade_ms"], 1_765_000_000_000_i64, "{q0}");
    assert_eq!(q0["ext_trade_ms"], 1_765_000_010_000_i64, "{q0}");
    assert_eq!(q0["overnight_trade_ms"], 1_765_000_020_000_i64, "{q0}");
    assert_eq!(q0["quote_time_ms"], 1_765_000_030_000_i64, "{q0}");
    assert_eq!(q0["ext_last"], 186.25, "{q0}");
    assert_eq!(q0["overnight_last"], 186.5, "{q0}");
}

#[tokio::test]
async fn webull_quotes_share_per_symbol_cache_across_batches_and_single_reads() {
    let w = world();
    w.set_up().await;
    w.approve(15 * 86_400).await;
    w.live.quote("AAPL", 185.0, 184.9, 185.1, 1_765_000_000_000);
    w.live.quote("MSFT", 415.0, 414.9, 415.1, 1_765_000_000_000);
    w.live.quote("NVDA", 140.0, 139.9, 140.1, 1_765_000_000_000);

    let n0 = sent_count(&w.live);
    let (s, v1) = w.get("/api/webull/quotes?symbols=AAPL,MSFT").await;
    assert_eq!(s, StatusCode::OK, "{v1}");
    let syms1: Vec<&str> = v1["quotes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|q| q["symbol"].as_str().unwrap())
        .collect();
    assert_eq!(syms1, vec!["AAPL", "MSFT"]);
    let snaps1: Vec<String> = sent_since(&w.live, n0)
        .into_iter()
        .filter(|req| req.contains("/market-data/stocks/snapshots/list"))
        .collect();
    assert_eq!(snaps1.len(), 1, "{snaps1:?}");

    let n1 = sent_count(&w.live);
    let (s, v2) = w.get("/api/webull/quotes?symbols=AAPL").await;
    assert_eq!(s, StatusCode::OK, "{v2}");
    let syms2: Vec<&str> = v2["quotes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|q| q["symbol"].as_str().unwrap())
        .collect();
    assert_eq!(syms2, vec!["AAPL"]);
    let snaps2: Vec<String> = sent_since(&w.live, n1)
        .into_iter()
        .filter(|req| req.contains("/market-data/stocks/snapshots/list"))
        .collect();
    assert_eq!(snaps2.len(), 0, "expected cache hit: {snaps2:?}");

    let n2 = sent_count(&w.live);
    let (s, v3) = w.get("/api/webull/quotes?symbols=AAPL,NVDA").await;
    assert_eq!(s, StatusCode::OK, "{v3}");
    let syms3: Vec<&str> = v3["quotes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|q| q["symbol"].as_str().unwrap())
        .collect();
    assert_eq!(syms3, vec!["AAPL", "NVDA"]);
    let snaps3: Vec<String> = sent_since(&w.live, n2)
        .into_iter()
        .filter(|req| req.contains("/market-data/stocks/snapshots/list"))
        .collect();
    assert_eq!(snaps3.len(), 1, "{snaps3:?}");
    assert!(snaps3[0].contains("NVDA"), "{snaps3:?}");
    assert!(!snaps3[0].contains("AAPL"), "{snaps3:?}");
}

#[tokio::test]
async fn webull_overnight_order_uses_webull_live_quote_when_schwab_is_stale() {
    let w = world();
    w.live_ready().await;
    // Sunday 2026-12-06 22:00 ET (inside Overnight)
    w.later(60 * 3600);
    let now_ms = w.now().timestamp_millis();
    let stale_schwab_ms = now_ms - 180_000 * 1000;
    w.schwab.answer(
        schwab::QUOTES_PATH,
        200,
        &format!(
            r#"{{"FBLG":{{"assetMainType":"EQUITY","symbol":"FBLG","realtime":true,"quote":{{"lastPrice":0.039,"bidPrice":0.038,"askPrice":0.040,"quoteTime":{stale_schwab_ms},"tradeTime":{stale_schwab_ms}}}}}}}"#
        ),
    );
    w.live.quote("FBLG", 0.038, 0.037, 0.039, now_ms - 5_000);
    web::webull_ticket::clear_quotes(&w.app);

    let typo = json!({
        "symbol": "FBLG",
        "side": "buy",
        "order_type": "limit",
        "qty": "10",
        "limit_price": "0.394",
        "stop_price": "0.030",
        "session": "overnight",
    });
    let (s, v) = w.preview(typo).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert!(
        v["facts"].to_string().contains("above the newest price"),
        "{v}"
    );
    assert!(
        v["facts"].to_string().contains("Webull's quote for FBLG"),
        "{v}"
    );

    let ok_order = json!({
        "symbol": "FBLG",
        "side": "buy",
        "order_type": "limit",
        "qty": "10",
        "limit_price": "0.038",
        "stop_price": "0.030",
        "session": "overnight",
    });
    let (s, v) = w.preview(ok_order.clone()).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let id = v["ref"].as_str().unwrap().to_string();
    let (s, v) = w.confirm_send(&id).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let body = w
        .live
        .sent
        .lock()
        .unwrap()
        .iter()
        .rev()
        .find(|x| x.method == "POST" && x.url.contains("/trading/orders/place"))
        .and_then(|x| x.body.clone())
        .unwrap();
    assert!(
        body.contains(r#""support_trading_session":"NIGHT""#),
        "{body}"
    );

    w.live.quote("FBLG", 0.038, 0.037, 0.039, now_ms - 65_000);
    web::webull_ticket::clear_quotes(&w.app);
    let (s, v) = w.preview(ok_order).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert!(v["facts"].to_string().contains("is 1 min 5 s old"), "{v}");
}

/// Alpaca's two feeds for FBLG: each trade's price and age, tonight's bid and ask and their age.
#[derive(Clone, Copy)]
struct Night {
    trade: (f64, i64),
    day: (f64, i64),
    bid: f64,
    ask: f64,
    age: i64,
}

const LONG_BEFORE: i64 = 6_265;

/// Overnight, when Webull gives this program no overnight prices and Schwab's stopped at 8 pm.
async fn night_world() -> (World, Arc<Mutex<Night>>) {
    let w = world();
    w.live_ready().await;
    let keys = json!({"vendor": "alpaca", "key": "PKTESTALPACAKEY00001", "secret": "testsecretofalpacatestsecretofalpaca0001"});
    let (s, v) = w.post("/api/setup/vendor", keys).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    w.later(60 * 3600);
    let now = w.now();
    let long_ago = now.timestamp_millis() - LONG_BEFORE * 1000;
    w.live.deny_overnight(true);
    w.live.quote("FBLG", 1.61, 1.44, 1.75, long_ago);
    w.schwab.answer(
        schwab::QUOTES_PATH,
        200,
        &format!(
            r#"{{"FBLG":{{"assetMainType":"EQUITY","symbol":"FBLG","realtime":true,"quote":{{"lastPrice":1.61,"bidPrice":1.44,"askPrice":1.75,"quoteTime":{long_ago},"tradeTime":{long_ago}}}}}}}"#
        ),
    );
    // The feed's trades run 15 minutes late.
    let night = Arc::new(Mutex::new(Night {
        trade: (1.50, 16 * 60),
        day: (1.61, LONG_BEFORE),
        bid: 1.50,
        ask: 1.55,
        age: 2,
    }));
    let n = night.clone();
    w.app
        .alpaca_market
        .use_snapshots(Arc::new(move |_syms, feed| {
            let n = *n.lock().unwrap();
            let ((last, last_age), age) = match feed {
                "overnight" => (n.trade, n.age),
                _ => (n.day, LONG_BEFORE),
            };
            let at = |s: i64| (now - chrono::Duration::seconds(s)).to_rfc3339();
            Ok(json!({"FBLG": {
                "latestTrade": {"p": last, "t": at(last_age)},
                "latestQuote": {"bp": n.bid, "ap": n.ask, "bs": 1, "as": 1, "t": at(age)},
            }})
            .to_string()
            .into_bytes())
        }));
    (w, night)
}

/// Changes what Alpaca says, once the answers kept for a second have run out.
async fn tonight(w: &World, night: &Mutex<Night>, change: impl FnOnce(&mut Night)) {
    change(&mut night.lock().unwrap());
    tokio::time::sleep(Duration::from_millis(1_100)).await;
    web::webull_ticket::clear_quotes(&w.app);
}

fn night_order(side: &str, limit: &str) -> Value {
    let mut b = json!({
        "symbol": "FBLG", "side": side, "order_type": "limit", "qty": "10",
        "limit_price": limit, "session": "overnight",
    });
    if side == "buy" {
        b["stop_price"] = json!("1.10");
    }
    b
}

async fn noted(w: &World, side: &str, limit: &str, says: &[&str]) {
    let (s, v) = w.preview(night_order(side, limit)).await;
    assert_eq!(s, StatusCode::OK, "{side} {limit}: {v}");
    let facts = v["facts"].to_string();
    for part in says {
        assert!(facts.contains(part), "{side} {limit} {part}: {v}");
    }
    if says.is_empty() {
        assert!(!facts.contains("newest price"), "{side} {limit}: {v}");
    }
}

#[tokio::test]
async fn with_no_overnight_price_from_webull_an_order_goes_by_alpaca_s_overnight_feed() {
    let (w, night) = night_world().await;
    noted(&w, "buy", "1.64", &[]).await;
    let far = "2.00 is 33% above the newest price, 1.50";
    let whose = "Alpaca's overnight quote for FBLG";
    noted(&w, "buy", "2.00", &[far, whose]).await;
    // An old one there is still tonight's, and newer than Schwab's from 8 pm.
    for (age, words) in [(136, "2 min 16 s old"), (330, "5 min 30 s old")] {
        tonight(&w, &night, |n| (n.trade.1, n.age) = (16 * 60, age)).await;
        noted(
            &w,
            "buy",
            "1.64",
            &["The newest price, 1.50, is", words, whose],
        )
        .await;
    }
    let (_, v) = w.preview(night_order("buy", "1.61")).await;
    let (s, v) = w.confirm_send(v["ref"].as_str().unwrap()).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(w.places(&w.live), 1);
}

#[tokio::test]
async fn with_alpaca_s_feeds_silent_an_overnight_order_goes_by_the_price_of_8_pm() {
    let (w, _night) = night_world().await;
    w.app
        .alpaca_market
        .use_snapshots(Arc::new(|_syms, _feed| Err("403".into())));
    noted(
        &w,
        "buy",
        "1.61",
        &["The newest price, 1.61, is 1 h 44 min old"],
    )
    .await;
}

/// Before tonight's first trade shows, the only last price is the day's.
#[tokio::test]
async fn an_overnight_buy_on_webull_is_set_beside_tonight_s_bid_and_ask_not_the_day_s_last() {
    let (w, night) = night_world().await;
    let day_only = |n: &mut Night| {
        n.trade = (2.50, 20 * 3600);
        n.day = (2.50, LONG_BEFORE);
    };
    tonight(&w, &night, day_only).await;
    noted(&w, "buy", "1.55", &[]).await;
    noted(
        &w,
        "buy",
        "2.70",
        &["2.70 is 74% above the newest price, 1.55"],
    )
    .await;
    // Crossed, the two say nothing. Webull's own price is as old as the day's last trade, and wins.
    tonight(&w, &night, |n| (n.bid, n.ask) = (1.60, 1.55)).await;
    noted(
        &w,
        "buy",
        "2.50",
        &[
            "The newest price, 1.61, is 1 h 44 min old",
            "Webull's quote for FBLG",
        ],
    )
    .await;
}

#[tokio::test]
async fn overnight_an_old_last_does_not_let_a_buy_below_the_average_through_on_webull() {
    let (w, night) = night_world().await;
    w.live.hold(webull::fake::CASH_ACCOUNT, "FBLG", 10.0, 1.55);
    w.live.last_price("FBLG", 1.61);
    for age in [2, 300] {
        let fallen = |n: &mut Night| {
            n.trade = (1.61, 20 * 3600);
            (n.bid, n.ask, n.age) = (1.20, 1.25, age);
        };
        tonight(&w, &night, fallen).await;
        let (s, v) = w.preview(night_order("buy", "1.25")).await;
        assert_eq!(s, StatusCode::BAD_REQUEST, "{age}: {v}");
        assert!(err(&v).contains("below avg cost"), "{age}: {v}");
    }
}

#[tokio::test]
async fn an_overnight_sale_far_from_tonight_s_bid_is_noted_and_goes() {
    let (w, night) = night_world().await;
    w.live.hold(webull::fake::CASH_ACCOUNT, "FBLG", 40.0, 1.40);
    w.live.last_price("FBLG", 1.61);
    let up = |n: &mut Night| (n.trade, n.bid, n.ask) = ((1.80, 16 * 60), 1.80, 1.90);
    tonight(&w, &night, up).await;
    noted(&w, "sell", "1.80", &[]).await;
    noted(
        &w,
        "sell",
        "1.47",
        &["1.47 is 18% below the newest price, 1.80"],
    )
    .await;
}

#[tokio::test]
async fn webull_ticket_includes_authoritative_phase() {
    let w = world();
    w.live_ready().await;
    let (s, v) = w.get("/api/webull/ticket").await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let p = v["phase"].as_str().expect("phase string");
    assert!(
        ["pre", "regular", "post", "night", "closed"].contains(&p),
        "unexpected phase: {p}"
    );
    let (s_live, v_live) = w.get("/api/webull/live/ticket").await;
    assert_eq!(s_live, StatusCode::OK, "{v_live}");
    assert_eq!(v_live["phase"], "regular");
    w.later(60 * 3600);
    let (s_night, v_night) = w.get("/api/webull/live/ticket").await;
    assert_eq!(s_night, StatusCode::OK, "{v_night}");
    assert_eq!(v_night["phase"], "night");
}

/// The path of every request since the `n`th, one letter each: the account list, open orders,
/// positions, one order by its id, a Send.
fn asked_since(f: &Fake, n: usize) -> String {
    let sent = f.sent.lock().unwrap();
    let letter = |url: &str| match url {
        u if u.contains("/trading/orders/place") => 's',
        u if u.contains("/trading/orders/get") => 'o',
        u if u.contains("/assets/positions") => 'p',
        u if u.contains("/account") && u.contains("list") => 'c',
        u if u.contains("open") => 'l',
        _ => '?',
    };
    sent[n..].iter().map(|s| letter(&s.url)).collect()
}

impl World {
    /// SPY held long in the cash account and trading on.
    async fn holding(qty: f64) -> World {
        let w = world();
        w.live_ready().await;
        w.live.hold(CASH_ACCOUNT, "SPY", qty, 480.0);
        w
    }

    /// Previews and sends one stock SELL; its client ref.
    async fn sold(&self, size: (&str, &str)) -> String {
        let r = self.held(sell_by(size)).await;
        let (_, v) = self.confirm_send(&r).await;
        assert_eq!(v["status"], "sent", "{size:?}: {v}");
        self.cid(&r)
    }

    fn shares(&self) -> f64 {
        self.live.held_now(CASH_ACCOUNT, "SPY")
    }

    /// The shares of the last order placed.
    fn last_qty(&self) -> String {
        let sent = self.live.sent.lock().unwrap();
        let place = |s: &&webull::fake::Sent| s.url.contains("/trading/orders/place");
        let body = sent.iter().rev().find(place).unwrap().body.clone().unwrap();
        let b: Value = serde_json::from_str(&body).unwrap();
        b["new_orders"][0]["quantity"].as_str().unwrap().to_string()
    }
}

fn sell_by(size: (&str, &str)) -> Value {
    let mut b =
        json!({"symbol": "SPY", "side": "sell", "order_type": "limit", "limit_price": "500"});
    b[size.0] = json!(size.1);
    b
}

// Order rules A5, C3: a stock SELL right after an earlier one filled, with no view between, is
// held on its first try at what is really left, by a percent or by shares, and that is what
// goes; sale after sale ends at none held and never under it.
#[tokio::test]
async fn a_live_stock_sale_right_after_one_filled_is_held_at_what_is_left_on_the_first_try() {
    for (filled, size, want) in [
        (50.0, ("percent", "100"), "50"),
        (50.0, ("percent", "50"), "25"),
        (50.0, ("qty", "50"), "50"),
        (20.0, ("percent", "100"), "80"),
        (20.0, ("qty", "80"), "80"),
    ] {
        let w = World::holding(100.0).await;
        let first = w.sold(("qty", "50")).await;
        w.live.fill(&first, filled, 500.0).unwrap();
        if filled < 50.0 {
            w.live.move_to(&first, "CANCELLED").unwrap();
        }
        let second = w.sold(size).await;
        assert_eq!(w.last_qty(), want, "{filled} {size:?}");
        w.live.fill(&second, want.parse().unwrap(), 500.0).unwrap();
        let left = 100.0 - filled - want.parse::<f64>().unwrap();
        assert_eq!(w.shares(), left, "{filled} {size:?}");
    }
    let w = World::holding(100.0).await;
    for (size, want) in [
        (("percent", "50"), "50"),
        (("percent", "50"), "25"),
        (("qty", "15"), "15"),
        (("percent", "100"), "10"),
    ] {
        let r = w.sold(size).await;
        assert_eq!(w.last_qty(), want);
        w.live.fill(&r, want.parse().unwrap(), 500.0).unwrap();
    }
    assert_eq!(w.shares(), 0.0);
    let (s, v) = w.preview(sell_by(("percent", "100"))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{v}");
}

// Order rules C1, C3: while an earlier SELL cannot be known, its shares stay held, a percent
// SELL is refused in plain words and never made smaller, a held one stays held, and nothing
// goes; once it can be known the same SELL is right on its first try.
#[tokio::test]
async fn a_live_stock_sale_not_read_back_keeps_its_shares_and_says_so() {
    for case in [
        "read fails",
        "answer lost",
        "positions behind",
        "bought meanwhile",
    ] {
        let w = World::holding(100.0).await;
        let r = w.held(sell_by(("qty", "50"))).await;
        let second = w.held(sell_by(("qty", "50"))).await;
        if case == "answer lost" {
            w.live
                .next_place(NextPlace::KeptButLost("timed out".into()));
        }
        if ["read fails", "answer lost"].contains(&case) {
            w.live.lose(webull::Call::Order, "timed out");
        }
        let said = if case == "answer lost" {
            "unclear"
        } else {
            "sent"
        };
        assert_eq!(w.confirm_send(&r).await.1["status"], said, "{case}");
        let first = w.cid(&r);
        if case == "positions behind" {
            w.live.positions_behind(true);
        }
        w.live.fill(&first, 50.0, 500.0).unwrap();
        if case == "bought meanwhile" {
            w.live.hold(CASH_ACCOUNT, "SPY", 70.0, 480.0);
        }
        let places = |w: &World| asked_since(&w.live, 0).matches('s').count();
        if ["read fails", "answer lost"].contains(&case) {
            let (_, v) = w.confirm_send(&second).await;
            assert_eq!(v["still_held"], true, "{case}: {v}");
            assert!(err(&v).contains("is not read back yet"), "{case}: {v}");
        }
        w.post("/api/webull/live/end", json!({ "ref": second }))
            .await;
        let (s, v) = w.preview(sell_by(("percent", "100"))).await;
        assert_eq!(s, StatusCode::BAD_REQUEST, "{case}: {v}");
        assert!(
            err(&v).starts_with(
                "Your earlier SELL of 50 SPY is not read back yet: try again in a few seconds."
            ),
            "{case}: {v}"
        );
        let (s, v) = w.preview(sell_by(("qty", "80"))).await;
        assert_eq!(s, StatusCode::BAD_REQUEST, "{case}: {v}");
        assert!(err(&v).contains("is not read back yet"), "{case}: {v}");
        assert_eq!(places(&w), 1, "{case}");

        w.live.answer_again(webull::Call::Order);
        w.live.positions_behind(false);
        w.live.hold(CASH_ACCOUNT, "SPY", 50.0, 480.0);
        let last = w.sold(("percent", "100")).await;
        assert_eq!(w.last_qty(), "50", "{case}");
        w.live.fill(&last, 50.0, 500.0).unwrap();
        assert_eq!(w.shares(), 0.0, "{case}");
    }
}

// A stock SELL held before an earlier one filled goes when it fits what is left, and is spent,
// never sent, when it is really over.
#[tokio::test]
async fn a_held_live_stock_sale_goes_or_ends_by_what_is_really_left() {
    for over in [false, true] {
        let w = World::holding(100.0).await;
        let first = w.held(sell_by(("qty", "50"))).await;
        let second = w.held(sell_by(("qty", "50"))).await;
        assert_eq!(w.confirm_send(&first).await.1["status"], "sent");
        w.live.fill(&w.cid(&first), 50.0, 500.0).unwrap();
        if over {
            w.live.hold(CASH_ACCOUNT, "SPY", 30.0, 480.0);
        }
        let (_, v) = w.confirm_send(&second).await;
        if over {
            assert!(err(&v).contains("no longer fits"), "{v}");
            assert_ne!(v["still_held"], true, "{v}");
            assert_eq!(asked_since(&w.live, 0).matches('s').count(), 1);
        } else {
            assert_eq!(v["status"], "sent", "{v}");
            w.live.fill(&w.cid(&second), 50.0, 500.0).unwrap();
            assert_eq!(w.shares(), 0.0);
        }
    }
}

// Reads are asked for only when an earlier SELL cannot be known without them.
#[tokio::test]
async fn a_live_stock_sale_with_no_unread_sale_before_it_asks_for_nothing_more() {
    for case in ["none", "known", "listed", "fits", "unread"] {
        let w = World::holding(100.0).await;
        if case != "none" {
            let first = w.sold(("qty", "50")).await;
            let n = if case == "listed" { 20.0 } else { 50.0 };
            w.live.fill(&first, n, 500.0).unwrap();
            if case == "known" {
                w.later(11);
                w.get("/api/webull/live/ticket").await;
            }
            if case == "fits" {
                w.live.hold(CASH_ACCOUNT, "SPY", 90.0, 480.0);
            }
        }
        let size = if case == "fits" {
            ("qty", "40")
        } else {
            ("percent", "100")
        };
        let n = w.live.sent.lock().unwrap().len();
        let (s, v) = w.preview(sell_by(size)).await;
        let preview = asked_since(&w.live, n);
        let n = w.live.sent.lock().unwrap().len();
        assert_eq!(s, StatusCode::OK, "{case}: {v}");
        let r = v["ref"].as_str().unwrap().to_string();
        assert_eq!(w.confirm_send(&r).await.1["status"], "sent", "{case}");
        let send = asked_since(&w.live, n);
        // The account list is kept a while once read.
        let want = match case {
            "none" => "clp",
            "unread" => "lpolp",
            _ => "lp",
        };
        assert_eq!((preview.as_str(), send.as_str()), (want, "lps"), "{case}");
    }
}

// Order rules A5, C1: a fill the ticket's own look learns first, while the positions still show
// its shares, frees none of them: a percent waits, a count goes only up to what is really left,
// and a held SELL over it stays held.
#[tokio::test]
async fn a_live_fill_learned_before_the_positions_show_it_never_sells_its_shares_again() {
    let w = World::holding(100.0).await;
    let first = w.held(sell_by(("qty", "50"))).await;
    let second = w.held(sell_by(("qty", "50"))).await;
    w.live.hold(CASH_ACCOUNT, "SPY", 80.0, 480.0);
    assert_eq!(w.confirm_send(&first).await.1["status"], "sent");
    w.live.positions_behind(true);
    w.live.fill(&w.cid(&first), 50.0, 500.0).unwrap();
    w.later(11);
    w.get("/api/webull/live/ticket").await;
    assert_eq!(w.shares(), 30.0);
    let late = "Your earlier SELL of 50 SPY is not read back yet: try again in a few seconds.";
    let (_, v) = w.confirm_send(&second).await;
    assert_eq!(v["still_held"], true, "{v}");
    assert!(err(&v).starts_with(late), "{v}");
    w.post("/api/webull/live/end", json!({ "ref": second }))
        .await;
    for size in [("percent", "100"), ("qty", "31"), ("qty", "80")] {
        let (s, v) = w.preview(sell_by(size)).await;
        assert_eq!(s, StatusCode::BAD_REQUEST, "{size:?}: {v}");
        assert!(err(&v).starts_with(late), "{size:?}: {v}");
    }
    let r = w.sold(("qty", "30")).await;
    w.live.fill(&r, 30.0, 500.0).unwrap();
    assert_eq!(w.shares(), 0.0);
}

// ---- One press of a pad key: priced, checked and sent in one request ----

const PRESS: &str = "/api/webull/live/press";

fn press(side: &str, size: (&str, &str), over: f64) -> Value {
    let mut b = json!({"symbol": "SPY", "side": side, "account_id": webull::fake::CASH_ACCOUNT});
    b[size.0] = json!(size.1);
    if over > 0.0 {
        b["over"] = json!(over);
    }
    b
}

/// Nothing went, nothing is held, and the answer says so.
fn nothing_went(w: &World, s: StatusCode, v: &Value, why: &str) {
    assert_eq!(s, StatusCode::BAD_REQUEST, "{v}");
    assert_eq!(v["not_sent"], true, "{v}");
    assert!(err(v).contains(why), "{v}");
    assert!(err(v).contains("Nothing was sent"), "{v}");
    assert_eq!(w.places(&w.live), 0, "{v}");
    for r in w.live_rows() {
        assert!(
            !["previewed", "sending", "sent"].contains(&r["status"].as_str().unwrap()),
            "{r:?}"
        );
    }
}

#[tokio::test]
async fn one_press_sends_one_live_buy_a_little_over_the_last_price() {
    let w = world();
    w.live_ready().await;
    w.live.set_cash(webull::fake::CASH_ACCOUNT, 1000.0);
    w.spy_quote(50.0, 49.99, 50.01, 1);
    let mut b = press("buy", ("qty", "2"), 0.05);
    // The price heard here goes before the page's.
    w.get("/api/schwab/quote?symbol=SPY").await;
    b["limit_price"] = json!("44.00");
    let (s, v) = w.post(PRESS, b).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["status"], "sent", "{v}");
    assert!(
        v["order"]
            .as_str()
            .unwrap()
            .contains("BUY 2 SPY, LIMIT 50.05"),
        "{v}"
    );
    assert_eq!(w.places(&w.live), 1);
    assert_eq!(w.places(&w.fake), 0, "paper got nothing");
    let body = placed(&w.live, 0);
    assert!(body.contains("\"limit_price\":\"50.05\""), "{body}");
    let rows = w.live_rows();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["status"], "sent");
}

#[tokio::test]
async fn a_press_by_percent_is_sized_from_the_account_read_here() {
    let w = world();
    w.live_ready().await;
    w.live.set_cash(webull::fake::CASH_ACCOUNT, 1000.0);
    w.live.hold(webull::fake::CASH_ACCOUNT, "SPY", 8.0, 50.0);
    w.spy_quote(50.0, 49.98, 50.01, 1);
    let (s, v) = w.post(PRESS, press("buy", ("percent", "25"), 0.05)).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["status"], "sent", "{v}");
    let (s, v) = w.post(PRESS, press("sell", ("percent", "50"), 0.0)).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["status"], "sent", "{v}");
    assert_eq!(w.places(&w.live), 2);
    let rows = w.live_rows();
    let said = |i: usize, k: &str| rows[i][k].as_str().unwrap().to_string();
    assert_eq!(
        (said(0, "side"), said(0, "limit_price")),
        ("buy".into(), "50.05".into())
    );
    assert_eq!(said(0, "qty").parse::<f64>().unwrap(), 4.0);
    assert_eq!(
        (said(1, "side"), said(1, "limit_price")),
        ("sell".into(), "49.98".into())
    );
    assert_eq!(said(1, "qty").parse::<f64>().unwrap(), 4.0);
}

#[tokio::test]
async fn a_press_that_may_not_go_sends_nothing_and_leaves_nothing_held() {
    let w = world();
    w.set_up().await;
    w.spy_quote(50.0, 49.99, 50.01, 1);
    let (s, v) = w.post(PRESS, press("buy", ("qty", "1"), 0.05)).await;
    nothing_went(&w, s, &v, "Webull LIVE trading is off");

    let w = world();
    w.live_ready().await;
    w.live.set_cash(webull::fake::CASH_ACCOUNT, 100_000.0);
    w.live.hold(webull::fake::CASH_ACCOUNT, "SPY", 3.0, 50.0);
    w.spy_quote(50.0, 49.99, 50.01, 1);
    // More shares than are free, a stock with none, a size or side that is no size or side.
    let (s, v) = w.post(PRESS, press("sell", ("qty", "4"), 0.0)).await;
    nothing_went(&w, s, &v, "");
    for b in [
        press("buy", ("qty", "0"), 0.05),
        press("buy", ("qty", "-5"), 0.05),
        press("buy", ("percent", "101"), 0.05),
        press("hold", ("qty", "1"), 0.05),
        press("buy", ("qty", "1"), 3.0),
        json!({"symbol": "SPY", "side": "buy"}),
    ] {
        let (s, v) = w.post(PRESS, b).await;
        nothing_went(&w, s, &v, "");
    }
    // An account that is not one of this login's.
    let mut b = press("buy", ("qty", "1"), 0.05);
    b["account_id"] = json!("not-mine");
    let (s, v) = w.post(PRESS, b).await;
    nothing_went(&w, s, &v, "");
}

#[tokio::test]
async fn a_press_with_no_price_of_now_goes_at_the_pages_or_not_at_all() {
    let w = world();
    w.live_ready().await;
    w.live.set_cash(webull::fake::CASH_ACCOUNT, 1000.0);
    w.schwab.answer(schwab::QUOTES_PATH, 500, "{}");
    let (s, v) = w.post(PRESS, press("buy", ("qty", "1"), 0.05)).await;
    nothing_went(&w, s, &v, "No live price for SPY");
    let mut b = press("buy", ("qty", "1"), 0.05);
    b["limit_price"] = json!("50.07");
    let (s, v) = w.post(PRESS, b).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(w.places(&w.live), 1);
    assert!(placed(&w.live, 0).contains("\"limit_price\":\"50.07\""));
}

/// What Webull was asked since request `n`, a letter each: the account list, the balance, the
/// working orders, the positions, one order, a Send.
fn press_asked(w: &World, n: usize) -> String {
    use webull::Call::*;
    let all = [
        (Accounts, 'a'),
        (Balance, 'b'),
        (OpenOrders, 'l'),
        (Positions, 'p'),
        (Order, 'o'),
        (Place, 's'),
    ];
    let letter = |a: &String| all.iter().find(|(c, _)| a.contains(c.path()));
    let asked = sent_since(&w.live, n);
    asked
        .iter()
        .map(|a| letter(a).map_or('?', |l| l.1))
        .collect()
}

/// The size of each order placed LIVE, in order.
fn press_sizes(w: &World) -> Vec<f64> {
    let size = |i| {
        let b: Value = serde_json::from_str(&placed(&w.live, i)).unwrap();
        let q = b["new_orders"][0]["quantity"].as_str().unwrap().to_string();
        q.parse().unwrap()
    };
    (0..w.places(&w.live)).map(size).collect()
}

fn went((s, v): &(StatusCode, Value)) {
    assert_eq!(*s, StatusCode::OK, "{v}");
    assert_eq!(v["status"], "sent", "{v}");
}

/// LIVE, with Webull's limits kept as in the running app, and the ticket open.
async fn press_world(cash: f64, shares: f64) -> World {
    let w = world();
    w.live_ready().await;
    w.live.set_cash(webull::fake::CASH_ACCOUNT, cash);
    if shares > 0.0 {
        w.live.hold(webull::fake::CASH_ACCOUNT, "SPY", shares, 50.0);
    }
    w.spy_quote(50.0, 49.99, 50.01, 1);
    paced_live(&w);
    w
}

async fn press_look(w: &World) {
    let (s, v) = w.get("/api/webull/live/ticket").await;
    assert_eq!(s, StatusCode::OK, "{v}");
}

#[tokio::test]
async fn quick_live_buys_ask_webull_for_nothing_but_the_orders_and_never_wait() {
    let w = press_world(100_000.0, 0.0).await;
    press_look(&w).await;
    let (n, t) = (sent_count(&w.live), Instant::now());
    let b = press("buy", ("qty", "2"), 0.05);
    let (one, two) = tokio::join!(w.post(PRESS, b.clone()), w.post(PRESS, b.clone()));
    let three = w.post(PRESS, b).await;
    let took = t.elapsed();
    for r in [&one, &two, &three] {
        went(r);
    }
    assert_eq!(press_asked(&w, n), "sss");
    assert_eq!(press_sizes(&w), [2.0, 2.0, 2.0]);
    assert!(took < Duration::from_millis(1500), "{took:?}");
}

#[tokio::test]
async fn a_live_buy_by_percent_goes_by_the_balance_the_ticket_shows() {
    let w = press_world(1000.0, 0.0).await;
    press_look(&w).await;
    w.later(9);
    let (n, t) = (sent_count(&w.live), Instant::now());
    went(&w.post(PRESS, press("buy", ("percent", "25"), 0.05)).await);
    let took = t.elapsed();
    assert_eq!(press_asked(&w, n), "s");
    assert_eq!(press_sizes(&w), [4.0]);
    assert!(took < Duration::from_millis(1000), "{took:?}");
    // The next percent is of what the first one left: the balance is read again.
    let n = sent_count(&w.live);
    went(&w.post(PRESS, press("buy", ("percent", "25"), 0.05)).await);
    assert_eq!(press_asked(&w, n), "bs");
}

#[tokio::test]
async fn an_old_balance_never_refuses_a_press() {
    let w = press_world(10.0, 0.0).await;
    press_look(&w).await;
    w.live.set_cash(webull::fake::CASH_ACCOUNT, 1000.0);
    let n = sent_count(&w.live);
    went(&w.post(PRESS, press("buy", ("qty", "2"), 0.05)).await);
    let asked = press_asked(&w, n);
    assert!(asked.contains('b') && asked.ends_with('s'), "{asked}");
    // What the account cannot pay by a new read is refused.
    let (s, v) = w.post(PRESS, press("buy", ("qty", "1000"), 0.05)).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{v}");
    assert_eq!(v["not_sent"], true, "{v}");
    assert_eq!(w.places(&w.live), 1);
}

#[tokio::test]
async fn two_quick_live_sells_are_each_sized_on_what_the_one_before_left() {
    let w = press_world(1000.0, 8.0).await;
    let (n, t) = (sent_count(&w.live), Instant::now());
    let b = press("sell", ("percent", "50"), 0.0);
    let (one, two) = tokio::join!(w.post(PRESS, b.clone()), w.post(PRESS, b));
    let took = t.elapsed();
    for r in [&one, &two] {
        went(r);
    }
    assert_eq!(press_sizes(&w), [4.0, 2.0]);
    let asked = press_asked(&w, n).replace('a', "");
    assert_eq!(asked.matches('l').count(), 2, "{asked}");
    assert_eq!(asked.matches('p').count(), 2, "{asked}");
    assert!(took < Duration::from_millis(1500), "{took:?}");
}

#[tokio::test]
async fn selling_all_twice_sends_one_live_order() {
    let w = press_world(1000.0, 8.0).await;
    let b = press("sell", ("percent", "100"), 0.0);
    let (one, two) = tokio::join!(w.post(PRESS, b.clone()), w.post(PRESS, b));
    let (sent, not) = match one.0 {
        StatusCode::OK => (one, two),
        _ => (two, one),
    };
    went(&sent);
    assert_eq!(not.0, StatusCode::BAD_REQUEST, "{}", not.1);
    assert_eq!(not.1["not_sent"], true, "{}", not.1);
    assert_eq!(press_sizes(&w), [8.0]);
}

#[tokio::test]
async fn a_live_sale_reads_the_shares_unless_the_ticket_just_did() {
    let w = press_world(1000.0, 8.0).await;
    press_look(&w).await;
    let n = sent_count(&w.live);
    went(&w.post(PRESS, press("sell", ("percent", "50"), 0.0)).await);
    assert_eq!(press_asked(&w, n), "s");
    // Three seconds on they are read again: more were bought elsewhere.
    tokio::time::sleep(Duration::from_millis(2100)).await;
    press_look(&w).await;
    w.later(3);
    w.live.hold(webull::fake::CASH_ACCOUNT, "SPY", 20.0, 50.0);
    let n = sent_count(&w.live);
    went(&w.post(PRESS, press("sell", ("percent", "50"), 0.0)).await);
    assert_eq!(press_asked(&w, n), "lps");
    assert_eq!(press_sizes(&w), [4.0, 8.0]);
}

#[tokio::test]
async fn a_live_sale_that_waits_for_webulls_limit_takes_the_tickets_look() {
    let w = press_world(1000.0, 8.0).await;
    let half = press("sell", ("percent", "50"), 0.0);
    went(&w.post(PRESS, half.clone()).await);
    // The ticket reads again a second later, and its answer is slow: the second read of the
    // working orders in two seconds, so the next press may not make a third.
    tokio::time::sleep(Duration::from_millis(1100)).await;
    *w.live_peek.delay.lock().unwrap() =
        Some((webull::Call::Positions, Duration::from_millis(400)));
    let n = sent_count(&w.live);
    let next = async {
        tokio::time::sleep(Duration::from_millis(150)).await;
        let t = Instant::now();
        (w.post(PRESS, half).await, t.elapsed())
    };
    let (_, (two, took)) = tokio::join!(press_look(&w), next);
    went(&two);
    assert_eq!(press_sizes(&w), [4.0, 2.0]);
    let asked = press_asked(&w, n);
    assert_eq!(asked.matches('l').count(), 1, "{asked}");
    assert!(took < Duration::from_millis(650), "{took:?}");
}

#[tokio::test]
async fn a_press_buys_under_the_average_cost_where_a_preview_does_not() {
    let w = press_world(100_000.0, 8.0).await;
    w.spy_quote(49.0, 48.99, 49.01, 1);
    let by_hand = json!({"symbol": "SPY", "side": "buy", "order_type": "limit", "qty": "1",
        "limit_price": "49.05", "stop_price": "48.00",
        "account_id": webull::fake::CASH_ACCOUNT});
    let (s, v) = w.post("/api/webull/live/preview", by_hand).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{v}");
    assert!(err(&v).contains("no averaging down"), "{v}");
    went(&w.post(PRESS, press("buy", ("qty", "1"), 0.05)).await);
    assert_eq!(press_sizes(&w), [1.0]);
}

#[tokio::test]
async fn a_sale_that_waits_for_the_last_fill_to_show_holds_back_no_other_press() {
    let w = press_world(100_000.0, 80.0).await;
    went(&w.post(PRESS, press("sell", ("qty", "50"), 0.0)).await);
    // Filled at once, and Webull's positions do not show it yet.
    w.live.positions_behind(true);
    let b: Value = serde_json::from_str(&placed(&w.live, 0)).unwrap();
    let id = b["new_orders"][0]["client_order_id"].as_str().unwrap();
    w.live.fill(id, 50.0, 50.0).unwrap();
    let other = async {
        tokio::time::sleep(Duration::from_millis(400)).await;
        let mut b = press("buy", ("qty", "3"), 0.05);
        b["symbol"] = json!("QQQ");
        b["limit_price"] = json!("10.05");
        let t = Instant::now();
        let r = w.post(PRESS, b).await;
        let took = t.elapsed();
        w.live.positions_behind(false);
        (r, took)
    };
    let (half, (buy, took)) =
        tokio::join!(w.post(PRESS, press("sell", ("percent", "50"), 0.0)), other);
    went(&buy);
    went(&half);
    assert!(took < Duration::from_millis(1000), "{took:?}");
    assert_eq!(press_sizes(&w), [50.0, 3.0, 15.0]);
}

#[tokio::test]
async fn a_later_buy_of_the_same_stock_never_passes_a_waiting_sale() {
    let w = press_world(100_000.0, 80.0).await;
    went(&w.post(PRESS, press("sell", ("qty", "50"), 0.0)).await);
    w.live.positions_behind(true);
    let b: Value = serde_json::from_str(&placed(&w.live, 0)).unwrap();
    let id = b["new_orders"][0]["client_order_id"].as_str().unwrap();
    w.live.fill(id, 50.0, 50.0).unwrap();
    let buy = async {
        tokio::time::sleep(Duration::from_millis(400)).await;
        w.post(PRESS, press("buy", ("qty", "3"), 0.05)).await
    };
    let shows = async {
        tokio::time::sleep(Duration::from_millis(700)).await;
        w.live.positions_behind(false);
    };
    let half = w.post(PRESS, press("sell", ("percent", "50"), 0.0));
    let (half, buy, ()) = tokio::join!(half, buy, shows);
    went(&half);
    went(&buy);
    assert_eq!(press_sizes(&w), [50.0, 15.0, 3.0]);
}

#[tokio::test]
async fn a_percent_buy_that_waits_for_the_balance_holds_back_no_other_press() {
    let w = press_world(1000.0, 0.0).await;
    let half = press("buy", ("percent", "50"), 0.05);
    went(&w.post(PRESS, half.clone()).await);
    let other = async {
        tokio::time::sleep(Duration::from_millis(300)).await;
        let mut b = press("buy", ("qty", "3"), 0.05);
        b["symbol"] = json!("QQQ");
        b["limit_price"] = json!("10.05");
        let t = Instant::now();
        (w.post(PRESS, b).await, t.elapsed())
    };
    let (two, (buy, took)) = tokio::join!(w.post(PRESS, half), other);
    went(&two);
    went(&buy);
    assert!(took < Duration::from_millis(1000), "{took:?}");
    assert_eq!(press_sizes(&w)[1], 3.0);
}

#[tokio::test]
async fn one_press_that_arrives_twice_is_one_order() {
    let w = press_world(100_000.0, 0.0).await;
    let mut b = press("buy", ("qty", "2"), 0.05);
    b["press_id"] = json!("p-1");
    let (one, two) = tokio::join!(w.post(PRESS, b.clone()), w.post(PRESS, b.clone()));
    went(&one);
    assert_ne!(two.1["not_sent"], true, "{}", two.1);
    // Once answered, a repeat gets the same answer.
    let three = w.post(PRESS, b.clone()).await;
    went(&three);
    assert_eq!(three.1, one.1);
    assert_eq!(w.places(&w.live), 1);
    b["press_id"] = json!("p-2");
    went(&w.post(PRESS, b).await);
    assert_eq!(w.places(&w.live), 2);
}

#[tokio::test]
async fn a_press_ends_the_preview_held_on_its_ticket_first() {
    let w = press_world(1000.0, 8.0).await;
    let r = w
        .held(
            json!({"symbol": "SPY", "side": "sell", "order_type": "limit", "qty": "8",
            "limit_price": "55.00", "account_id": webull::fake::CASH_ACCOUNT}),
        )
        .await;
    let mut b = press("sell", ("percent", "50"), 0.0);
    b["ends"] = json!(r);
    went(&w.post(PRESS, b).await);
    assert_eq!(press_sizes(&w), [4.0]);
    let (s, v) = w.post("/api/webull/live/send", json!({ "ref": r })).await;
    assert_ne!(s, StatusCode::OK, "{v}");
    assert_eq!(w.places(&w.live), 1);
}

#[tokio::test]
async fn a_press_by_an_older_look_marks_no_order_from_it() {
    let w = press_world(100_000.0, 0.0).await;
    let far = json!({"symbol": "SPY", "side": "buy", "order_type": "limit", "qty": "1",
        "limit_price": "40.00", "stop_price": "39.00",
        "account_id": webull::fake::CASH_ACCOUNT});
    let r = w.held(far).await;
    went(&w.confirm_send(&r).await);
    press_look(&w).await;
    let row = w.live_rows()[0].clone();
    let (s, v) = w
        .post("/api/webull/live/cancel", json!({ "id": row["id"] }))
        .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let before = w.live_rows()[0].clone();
    w.later(20);
    w.spy_quote(50.0, 49.99, 50.01, 1);
    let n = sent_count(&w.live);
    went(&w.post(PRESS, press("buy", ("qty", "2"), 0.05)).await);
    assert_eq!(press_asked(&w, n), "s");
    assert_eq!(w.live_rows()[0], before);
}

#[tokio::test]
async fn a_live_press_outside_regular_hours_asks_no_price_twice() {
    let w = press_world(1000.0, 8.0).await;
    w.later(7 * 3600);
    w.spy_quote(50.0, 49.99, 50.01, 1);
    let n = w.schwab.count_of("GET", schwab::QUOTES_PATH);
    for (side, over) in [("buy", 0.05), ("sell", 0.0)] {
        let mut b = press(side, ("qty", "1"), over);
        b["session"] = json!("extended");
        went(&w.post(PRESS, b).await);
    }
    assert!(w.schwab.count_of("GET", schwab::QUOTES_PATH) <= n + 1);
    let last = placed(&w.live, 1);
    assert!(last.contains("\"limit_price\":\"49.99\""), "{last}");
}

#[tokio::test]
async fn a_press_needs_the_login_and_a_body_it_knows() {
    let w = world();
    w.live_ready().await;
    w.spy_quote(50.0, 49.99, 50.01, 1);
    let mut b = press("buy", ("qty", "1"), 0.05);
    b["order_type"] = json!("market");
    let (s, v) = w.post(PRESS, b).await;
    assert!(s.is_client_error(), "{v}");
    assert_eq!(w.places(&w.live), 0);
    assert!(w.live_rows().is_empty());
}
