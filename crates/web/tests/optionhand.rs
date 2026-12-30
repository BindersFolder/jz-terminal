use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use alerts::FakeMessenger;
use axum::http::StatusCode;
use broker::{
    BrokerContract, BrokerExecution, BrokerPosition, BrokerResult, Change, ContractInfo,
    ExecutionWithContract, OpenOrder, OptionInfo, OptionOrderSpec, OrderSpec, Placed,
    PositionWithContract, Preview, Quote,
};
use chrono::{DateTime, NaiveDate, Utc};
use engine::{Engine, OrderPort, calendar};
use serde_json::{Value, json};
use station_core::{Mode, Settings, Side};
use store::Store;

#[path = "common/world.rs"]
#[allow(dead_code)]
mod common;
#[path = "common/router.rs"]
#[allow(dead_code)]
mod router;
use common::PASSWORD;

const CON: i32 = 756733123;

#[derive(Default)]
struct Port {
    account: Mutex<Option<String>>,
    positions: Mutex<Vec<PositionWithContract>>,
    open: Mutex<Vec<OpenOrder>>,
    completed: Mutex<Vec<OpenOrder>>,
    execs: Mutex<Vec<ExecutionWithContract>>,
    next: AtomicUsize,
}

fn contract() -> BrokerContract {
    BrokerContract {
        con_id: CON,
        sec_type: "OPT".into(),
        symbol: "SPY".into(),
        currency: "USD".into(),
        expiry: "20261218".into(),
        strike: 600.0,
        right: "C".into(),
        multiplier: "100".into(),
        local_symbol: "SPY   261218C00600000".into(),
        trading_class: "SPY".into(),
    }
}

fn preview() -> Preview {
    Preview {
        status: "PreSubmitted".into(),
        commission: Some(1.30),
        initial_margin_change: Some(0.0),
        warning: String::new(),
        reject_reason: String::new(),
        notices: vec![],
    }
}

impl OrderPort for Port {
    async fn account(&self) -> BrokerResult<String> {
        Ok(self
            .account
            .lock()
            .unwrap()
            .clone()
            .unwrap_or_else(|| "DU0000001".into()))
    }
    async fn details(&self, symbol: &str, _sec_type: &str) -> BrokerResult<Vec<ContractInfo>> {
        Ok(vec![ContractInfo {
            symbol: symbol.into(),
            sec_type: "STK".into(),
            stock_type: "ETF".into(),
            long_name: format!("{symbol} test fund"),
            primary_exchange: "ARCA".into(),
            currency: "USD".into(),
            category: String::new(),
            order_types: vec![],
        }])
    }
    async fn preview_order(&self, _spec: &OrderSpec) -> BrokerResult<Preview> {
        Ok(preview())
    }
    async fn place_order(&self, _spec: &OrderSpec) -> BrokerResult<Placed> {
        Err(broker::BrokerError::Broker("no stock order here".into()))
    }
    async fn cancel_order(&self, _order_id: i32) -> BrokerResult<String> {
        Ok("cancelled".into())
    }
    async fn modify_order(&self, _change: &Change) -> BrokerResult<Placed> {
        Err(broker::BrokerError::Broker("no change here".into()))
    }
    async fn open_orders(&self) -> BrokerResult<Vec<OpenOrder>> {
        Ok(self.open.lock().unwrap().clone())
    }
    async fn completed_orders(&self) -> BrokerResult<Vec<OpenOrder>> {
        Ok(self.completed.lock().unwrap().clone())
    }
    async fn executions(&self) -> BrokerResult<Vec<BrokerExecution>> {
        Ok(vec![])
    }
    async fn positions(&self) -> BrokerResult<Vec<BrokerPosition>> {
        Ok(self
            .positions
            .lock()
            .unwrap()
            .iter()
            .map(|p| p.position.clone())
            .collect())
    }
    async fn daily_bars(&self, _s: &str, _d: u32) -> BrokerResult<Vec<station_core::Bar>> {
        Ok(vec![])
    }
    async fn adjusted_daily_bars(
        &self,
        _s: &str,
        _span: broker::BarSpan,
    ) -> BrokerResult<Vec<station_core::Bar>> {
        Ok(vec![])
    }
    async fn executions_full(&self) -> BrokerResult<Vec<ExecutionWithContract>> {
        Ok(self.execs.lock().unwrap().clone())
    }
    async fn positions_full(&self) -> BrokerResult<Vec<PositionWithContract>> {
        Ok(self.positions.lock().unwrap().clone())
    }
    async fn option_details(
        &self,
        _u: &str,
        _e: &str,
        _s: f64,
        _r: &str,
    ) -> BrokerResult<Vec<OptionInfo>> {
        Ok(vec![OptionInfo {
            contract: contract(),
            min_tick: 0.01,
        }])
    }
    async fn option_quote(&self, _con_id: i32) -> BrokerResult<Quote> {
        Ok(Quote {
            last: None,
            bid: Some(3.0),
            ask: Some(3.2),
            close: None,
            last_time: None,
            data_type: None,
            notices: vec![],
        })
    }
    async fn preview_option_order(&self, _spec: &OptionOrderSpec) -> BrokerResult<Preview> {
        Ok(preview())
    }
    async fn place_option_order(&self, spec: &OptionOrderSpec) -> BrokerResult<Placed> {
        let id = 900 + self.next.fetch_add(1, SeqCst) as i32;
        self.open.lock().unwrap().push(OpenOrder {
            order_id: id,
            parent_id: 0,
            order_ref: spec.order_ref.clone(),
            symbol: "SPY".into(),
            side: spec.side.as_str().into(),
            shares: spec.contracts as f64,
            order_type: "LMT".into(),
            status: "Submitted".into(),
            aux_price: None,
        });
        Ok(Placed {
            order_id: id,
            stop_order_id: None,
            status: "working".into(),
            detail: "Submitted".into(),
        })
    }
    async fn cancel_option_order(&self, _order_id: i32) -> BrokerResult<String> {
        Ok("cancel sent".into())
    }
}

impl Port {
    fn hold(&self, n: f64) {
        let mut p = self.positions.lock().unwrap();
        p.clear();
        p.push(PositionWithContract {
            position: BrokerPosition {
                symbol: "SPY".into(),
                shares: n,
                average_cost: 300.0,
                sec_type: "OPT".into(),
                currency: "USD".into(),
            },
            contract: contract(),
        });
    }
}

fn exec(r: &str, id: &str, n: f64, price: f64) -> ExecutionWithContract {
    ExecutionWithContract {
        execution: BrokerExecution {
            exec_id: id.into(),
            order_id: 900,
            order_ref: r.into(),
            symbol: "SPY".into(),
            side: Side::Buy,
            shares: n,
            price,
            commission: Some(0.65),
            time: "2026-12-02T15:00:00Z".into(),
        },
        contract: contract(),
        exercise: String::new(),
    }
}

type TestApp = common::App<Port>;

struct World {
    dir: tempfile::TempDir,
    app: TestApp,
    port: Arc<Port>,
    store: Arc<Store>,
    now: Arc<Mutex<DateTime<Utc>>>,
    cookie: Mutex<Option<String>>,
}

fn at(day: u32, h: u32, m: u32) -> DateTime<Utc> {
    calendar::ny_time(NaiveDate::from_ymd_opt(2026, 12, day).unwrap(), h, m)
}

fn world() -> World {
    let now = Arc::new(Mutex::new(at(2, 10, 0)));
    let dir = tempfile::tempdir().unwrap();
    common::project(dir.path());
    let store = Arc::new(Store::open_in_memory().unwrap());
    let msgs = Arc::new(FakeMessenger::new(1));
    let port = Arc::new(Port::default());
    let n = now.clone();
    let clock: engine::Clock = Arc::new(move || *n.lock().unwrap());
    let app = common::app_tuned(dir.path(), &store, &port, &msgs, clock, common::at_once);
    World {
        dir,
        app,
        port,
        store,
        now,
        cookie: Mutex::new(None),
    }
}

impl World {
    async fn call(&self, method: &str, path: &str, body: Option<Value>) -> (StatusCode, Value) {
        let c = self.cookie.lock().unwrap().clone();
        let req = common::request(method, path, body, c);
        let got = common::answer(&self.app, req, &self.cookie).await;
        (got.status, got.json_or_words())
    }
    async fn post(&self, path: &str, body: Value) -> (StatusCode, Value) {
        self.call("POST", path, Some(body)).await
    }
    async fn hand(&self) -> Value {
        let (s, v) = self.call("GET", "/api/options/hand", None).await;
        assert_eq!(s, StatusCode::OK, "{v}");
        v
    }
    async fn set_up(&self) {
        let (s, v) = self
            .post("/api/setup/password", json!({"password": PASSWORD}))
            .await;
        assert_eq!(s, StatusCode::OK, "{v}");
    }
    fn set(&self, t: DateTime<Utc>) {
        *self.now.lock().unwrap() = t;
    }
    async fn buy(&self, contracts: u32, limit: f64) -> String {
        let row = json!({
            "underlying": "SPY", "expiry": "2026-12-18", "strike": 600.0, "right": "C",
            "root": "SPY", "side": "BUY_TO_OPEN", "contracts": contracts, "limit": limit,
        });
        let (_, pv) = self.post("/api/ticket/option/preview", row).await;
        assert_eq!(pv["passed"], true, "{pv}");
        let (_, v) = self
            .post(
                "/api/ticket/option/send",
                json!({"preview_id": pv["preview_id"], "tick": pv["need_tick"] == true}),
            )
            .await;
        assert_eq!(v["sent"], true, "{v}");
        v["order_ref"].as_str().unwrap().to_string()
    }
    async fn preview(&self, act: &str, body: Value) -> Value {
        let (s, v) = self
            .post(&format!("/api/options/hand/{act}/preview"), body)
            .await;
        assert_eq!(s, StatusCode::OK, "{v}");
        v
    }
    async fn confirm(&self, act: &str, body: Value) -> (StatusCode, Value) {
        self.post(&format!("/api/options/hand/{act}/confirm"), body)
            .await
    }
    fn own(&self, mode: Mode) -> f64 {
        self.store.option_own(mode, CON as i64).unwrap()
    }
    fn halts(&self) -> Vec<store::OptionHalt> {
        self.store.option_halts(Some("me"), Mode::Paper).unwrap()
    }
}

async fn hold_two(w: &World) -> String {
    let r = w.buy(2, 3.10).await;
    w.port.hold(2.0);
    w.port
        .execs
        .lock()
        .unwrap()
        .push(exec(&r, "0001.01", 2.0, 3.0));
    let mut o = w.port.open.lock().unwrap().remove(0);
    o.status = "Filled".into();
    w.port.completed.lock().unwrap().push(o);
    w.app.host.engine.sync().await.unwrap();
    r
}

async fn a_difference(w: &World) {
    hold_two(w).await;
    w.port.hold(3.0);
    w.app.host.engine.sync().await.unwrap();
    let h = w.halts();
    assert_eq!(h.len(), 1, "{h:?}");
    assert_eq!(h[0].reason, "option_mismatch");
}

fn id(v: &Value) -> String {
    v["confirm_id"]
        .as_str()
        .unwrap_or_else(|| panic!("a confirm id: {v}"))
        .to_string()
}

fn lines(v: &Value) -> String {
    v["shown"]["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l.as_str().unwrap())
        .collect::<Vec<_>>()
        .join("\n")
}

fn previews_body(act: &str) -> Value {
    match act {
        "my-trade" | "checked" => json!({"con_id": CON}),
        "undo" => json!({}),
        "missed-fill" => {
            json!({"order_ref": "meopt-20261202-1-BUY", "contracts": 1, "price": 3.0, "commission": 0.65, "filled_at": "2026-12-02T15:00:00Z"})
        }
        "take-back" | "book-beside" => json!({"exec_id": "0001.01"}),
        "swap" | "take-out" => json!({"hand_id": "manual-1", "exec_id": "0001.01"}),
        _ => json!({"order_ref": "meopt-20261202-1-BUY"}),
    }
}

const ACTS: [&str; 9] = [
    "my-trade",
    "undo",
    "missed-fill",
    "take-back",
    "checked",
    "swap",
    "book-beside",
    "take-out",
    "did-not-fill",
];

#[tokio::test]
async fn the_hand_endpoints_need_jeszies_session_and_name_no_book() {
    let w = world();
    let hand = router::writes("/api/options/hand/");
    assert_eq!(hand.len(), 18);
    for p in &hand {
        assert!(!router::ORDER_ENDPOINTS.contains(&p.as_str()), "{p}");
    }
    for act in ACTS {
        assert!(hand.contains(&format!("/api/options/hand/{act}/preview")));
        assert!(hand.contains(&format!("/api/options/hand/{act}/confirm")));
    }
    w.set_up().await;
    let signed_in = w.cookie.lock().unwrap().clone();
    *w.cookie.lock().unwrap() = None;
    let (s, _) = w.call("GET", "/api/options/hand", None).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    for act in ACTS {
        let (s, _) = w.preview_raw(act, previews_body(act)).await;
        assert_eq!(s, StatusCode::UNAUTHORIZED, "{act}");
        let (s, _) = w.confirm(act, json!({"confirm_id": "x"})).await;
        assert_eq!(s, StatusCode::UNAUTHORIZED, "{act}");
    }
    *w.cookie.lock().unwrap() = signed_in;
    for act in ACTS {
        for extra in [
            json!({"strategy": "bot1"}),
            json!({"mode": "live"}),
            json!({"book": "bot1"}),
            json!({"account": "live"}),
        ] {
            let mut b = previews_body(act);
            for (k, x) in extra.as_object().unwrap() {
                b[k] = x.clone();
            }
            let (s, _) = w.preview_raw(act, b).await;
            assert!(s.is_client_error(), "{act} took {extra}: {s}");
            let mut c = json!({"confirm_id": "x"});
            for (k, x) in extra.as_object().unwrap() {
                c[k] = x.clone();
            }
            let (s, _) = w.confirm(act, c).await;
            assert!(s.is_client_error(), "{act}'s confirm took {extra}: {s}");
        }
        let (s, _) = w
            .confirm(act, json!({"confirm_id": "x", "con_id": CON}))
            .await;
        assert!(s.is_client_error(), "{act}'s confirm took an id: {s}");
    }
}

impl World {
    async fn preview_raw(&self, act: &str, body: Value) -> (StatusCode, Value) {
        self.post(&format!("/api/options/hand/{act}/preview"), body)
            .await
    }
}

#[tokio::test]
async fn my_trade_and_its_undo_from_their_confirms() {
    let w = world();
    w.set_up().await;
    a_difference(&w).await;
    let read = w.hand().await;
    let offers = read["halts"][0]["offers"].as_array().unwrap();
    assert!(offers.iter().any(|o| o["act"] == "my-trade"), "{read}");
    assert!(read["undo"].is_null(), "{read}");
    let pv = w.preview("my-trade", json!({"con_id": CON})).await;
    assert_eq!(pv["ok"], true, "{pv}");
    assert_eq!(pv["need_proof"], false);
    let words = lines(&pv);
    assert!(words.contains("Yours 0 -> 1"), "{words}");
    assert!(
        pv["shown"]["counts"]["words"]
            .as_str()
            .unwrap()
            .contains("holds 3; the book 2; yours 0"),
        "{pv}"
    );
    assert_eq!(w.own(Mode::Paper), 0.0, "a Preview changes nothing");
    let c = json!({"confirm_id": id(&pv)});
    let (s, v) = w.confirm("my-trade", c.clone()).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["ok"], true, "{v}");
    assert_eq!(w.own(Mode::Paper), 1.0);
    assert!(w.halts().is_empty());
    let (_, v) = w.confirm("my-trade", c).await;
    assert_eq!(v["again"], true, "used once: {v}");
    let read = w.hand().await;
    assert_eq!(read["undo"]["act"], "undo", "{read}");
    let pv = w.preview("undo", json!({})).await;
    assert!(lines(&pv).contains("Undo"), "{pv}");
    let (_, v) = w.confirm("undo", json!({"confirm_id": id(&pv)})).await;
    assert_eq!(v["ok"], true, "{v}");
    assert_eq!(w.own(Mode::Paper), 0.0);
    assert_eq!(w.halts().len(), 1, "the difference halts again");
}

#[tokio::test]
async fn a_confirm_id_is_this_sessions_and_this_acts_once_within_ten_minutes() {
    let w = world();
    w.set_up().await;
    a_difference(&w).await;
    let pv = w.preview("my-trade", json!({"con_id": CON})).await;
    let (_, v) = w.confirm("checked", json!({"confirm_id": id(&pv)})).await;
    assert_eq!(v["again"], true, "{v}");
    assert!(
        v["said"].as_str().unwrap().contains("My trade (option)"),
        "{v}"
    );
    let (_, v) = w.confirm("my-trade", json!({"confirm_id": id(&pv)})).await;
    assert_eq!(v["again"], true, "spent by the wrong use: {v}");
    assert_eq!(w.own(Mode::Paper), 0.0);
    let pv = w.preview("my-trade", json!({"con_id": CON})).await;
    w.app.age_hand_confirms(Duration::from_secs(600));
    let (_, v) = w.confirm("my-trade", json!({"confirm_id": id(&pv)})).await;
    assert_eq!(v["again"], true, "{v}");
    assert_eq!(w.own(Mode::Paper), 0.0);
    let pv = w.preview("my-trade", json!({"con_id": CON})).await;
    let (s, _) = w.post("/api/login", json!({"password": PASSWORD})).await;
    assert_eq!(s, StatusCode::OK);
    let (_, v) = w.confirm("my-trade", json!({"confirm_id": id(&pv)})).await;
    assert_eq!(v["again"], true, "{v}");
    assert!(
        v["said"].as_str().unwrap().contains("another sign-in"),
        "{v}"
    );
    assert_eq!(w.own(Mode::Paper), 0.0);
    let pv = w.preview("my-trade", json!({"con_id": CON})).await;
    let (_, v) = w
        .confirm(
            "my-trade",
            json!({"confirm_id": id(&pv), "password": PASSWORD}),
        )
        .await;
    assert_eq!(v["again"], true, "{v}");
    assert_eq!(w.own(Mode::Paper), 0.0);
    let pv = w.preview("my-trade", json!({"con_id": CON})).await;
    let c = json!({"confirm_id": id(&pv)});
    let (a, b) = tokio::join!(w.confirm("my-trade", c.clone()), w.confirm("my-trade", c));
    let done = [&a, &b].iter().filter(|(_, v)| v["ok"] == true).count();
    assert_eq!(done, 1, "{a:?} {b:?}");
    assert_eq!(w.own(Mode::Paper), 1.0);
}

#[tokio::test]
async fn never_inside_a_bots_run() {
    let w = world();
    w.set_up().await;
    a_difference(&w).await;
    for t in [at(2, 8, 0), at(2, 9, 44), at(2, 16, 0), at(2, 18, 30)] {
        w.set(t);
        let v = w.preview("my-trade", json!({"con_id": CON})).await;
        assert_eq!(v["ok"], false, "{t}: {v}");
        assert!(v["said"].as_str().unwrap().starts_with("Not now"), "{v}");
    }
    w.set(at(2, 9, 45));
    let pv = w.preview("my-trade", json!({"con_id": CON})).await;
    assert_eq!(pv["ok"], true, "{pv}");
    w.set(at(2, 9, 0));
    let (_, v) = w.confirm("my-trade", json!({"confirm_id": id(&pv)})).await;
    assert_eq!(v["ok"], false, "{v}");
    assert_eq!(w.own(Mode::Paper), 0.0);
    w.store
        .set_host_state("host", Mode::Paper, "evening:2026-12-02", "x")
        .unwrap();
    w.set(at(2, 18, 30));
    let (_, v) = w.confirm("my-trade", json!({"confirm_id": id(&pv)})).await;
    assert_eq!(v["ok"], true, "the id was kept while refused: {v}");
    assert_eq!(w.own(Mode::Paper), 1.0);
    w.set(at(5, 8, 30));
    let v = w.preview("undo", json!({})).await;
    assert_eq!(v["ok"], true, "a Saturday: {v}");
}

#[tokio::test]
async fn did_not_fill_for_a_gone_buy_and_never_for_an_expired_contract() {
    let w = world();
    w.set_up().await;
    let r = w.buy(1, 3.10).await;
    w.port.open.lock().unwrap().clear();
    w.store
        .update_option_order(Mode::Paper, &r, "gone", None, "test")
        .unwrap();
    let read = w.hand().await;
    assert!(
        read["gone_buys"].as_array().unwrap().is_empty(),
        "its day is not over: {read}"
    );
    w.set(at(3, 10, 0));
    let read = w.hand().await;
    let g = &read["gone_buys"][0];
    assert_eq!(g["order_ref"], r.as_str(), "{read}");
    assert_eq!(g["offers"][0]["act"], "did-not-fill");
    let pv = w.preview("did-not-fill", json!({"order_ref": r})).await;
    assert_eq!(pv["ok"], true, "{pv}");
    let words = lines(&pv);
    assert!(words.contains("It frees $310.00"), "{words}");
    assert!(words.contains("Your word that it did not fill"), "{words}");
    assert!(words.contains("sold again in IBKR's app"), "{words}");
    assert!(pv["shown"]["counts"]["words"].is_string(), "{pv}");
    let (_, v) = w
        .confirm("did-not-fill", json!({"confirm_id": id(&pv)}))
        .await;
    assert_eq!(v["ok"], true, "{v}");
    let o = w
        .store
        .option_order_by_ref(Mode::Paper, &r)
        .unwrap()
        .unwrap();
    assert_eq!(o.status, "cancelled");
    w.set(at(3, 10, 5));
    let r2 = w.buy(1, 3.10).await;
    w.port.open.lock().unwrap().clear();
    w.store
        .update_option_order(Mode::Paper, &r2, "gone", None, "test")
        .unwrap();
    let pv = w.preview("did-not-fill", json!({"order_ref": r2})).await;
    w.set(at(21, 10, 0));
    let read = w.hand().await;
    let g = &read["gone_buys"][0];
    assert!(g["offers"].as_array().unwrap().is_empty(), "{read}");
    assert_eq!(g["instead"], web::optionhand::EXPIRED_TIED);
    let v = w.preview("did-not-fill", json!({"order_ref": r2})).await;
    assert_eq!(v["ok"], false);
    assert_eq!(v["said"], web::optionhand::EXPIRED_TIED);
    let (_, v) = w
        .confirm("did-not-fill", json!({"confirm_id": id(&pv)}))
        .await;
    assert_eq!(v["ok"], false, "{v}");
    assert_eq!(
        w.store
            .option_order_by_ref(Mode::Paper, &r2)
            .unwrap()
            .unwrap()
            .status,
        "gone"
    );
}

#[tokio::test]
async fn missed_fill_then_swap_or_book_beside_for_an_execution_held_back() {
    let w = world();
    w.set_up().await;
    let r = w.buy(3, 3.10).await;
    w.port.open.lock().unwrap()[0].status = "Cancelled".into();
    w.port.hold(1.0);
    let missed = |at: &str, price: f64, commission: f64| json!({"order_ref": r, "contracts": 1, "price": price, "commission": commission, "filled_at": at});
    for (body, why) in [
        (
            missed("2026-12-02T13:00:00Z", 3.0, 0.65),
            "inside its session",
        ),
        (
            missed("2026-12-01T15:00:00Z", 3.0, 0.65),
            "inside its session",
        ),
        (
            missed("2026-12-02T16:00:00Z", 3.0, 0.65),
            "not later than now",
        ),
        (
            missed("2026-12-02T15:00:00Z", 3.5, 0.65),
            "outside the order's limit",
        ),
        (missed("2026-12-02T15:00:00Z", 3.0, 25.0), "The commission"),
    ] {
        let v = w.preview("missed-fill", body).await;
        assert_eq!(v["ok"], false, "{v}");
        assert!(v["said"].as_str().unwrap().contains(why), "{why}: {v}");
    }
    let pv = w
        .preview("missed-fill", missed("2026-12-02T15:00:00Z", 3.0, 0.65))
        .await;
    assert_eq!(pv["ok"], true, "{pv}");
    assert!(lines(&pv).contains("10:00 am"), "{pv}");
    let (_, v) = w
        .confirm("missed-fill", json!({"confirm_id": id(&pv)}))
        .await;
    assert_eq!(v["ok"], true, "{v}");
    let manual = format!("manual-{r}-1");
    w.port
        .execs
        .lock()
        .unwrap()
        .push(exec(&r, "0096.01", 1.0, 2.95));
    w.app.host.engine.sync().await.unwrap();
    w.app.host.engine.sync().await.unwrap();
    let h = w.halts();
    assert_eq!(h.len(), 1, "{h:?}");
    assert_eq!(h[0].reason, "option_hand_and_real");
    let read = w.hand().await;
    let acts: Vec<&str> = read["halts"][0]["offers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|o| o["act"].as_str().unwrap())
        .collect();
    for a in ["swap", "book-beside", "checked", "take-back"] {
        assert!(acts.contains(&a), "{a}: {read}");
    }
    let v = w
        .preview("swap", json!({"hand_id": manual, "exec_id": "0001.99"}))
        .await;
    assert_eq!(v["ok"], false, "{v}");
    let v = w
        .preview("swap", json!({"hand_id": "0096.01", "exec_id": "0096.01"}))
        .await;
    assert_eq!(v["ok"], false, "{v}");
    let v = w
        .preview("book-beside", json!({"exec_id": "0001.99"}))
        .await;
    assert_eq!(v["ok"], false, "{v}");
    let beside = w
        .preview("book-beside", json!({"exec_id": "0096.01"}))
        .await;
    assert_eq!(beside["ok"], true, "{beside}");
    assert_eq!(
        beside["shown"]["lines"][0],
        "Only if IBKR filled this as well as the fill you booked by hand."
    );
    assert_eq!(
        beside["shown"]["versions"]["hand"][0]["id"],
        manual.as_str()
    );
    assert_eq!(beside["shown"]["versions"]["ibkr"]["id"], "0096.01");
    assert!(beside["shown"]["versions"]["ibkr"]["time"].is_string());
    assert!(beside["shown"]["counts"]["words"].is_string());
    let checked = w
        .preview("checked", json!({"con_id": CON, "exec_id": "0096.01"}))
        .await;
    assert!(
        lines(&checked).contains("What it leaves unbooked"),
        "{checked}"
    );
    let pv = w
        .preview("swap", json!({"hand_id": manual, "exec_id": "0096.01"}))
        .await;
    assert_eq!(pv["ok"], true, "{pv}");
    let shown = &pv["shown"]["versions"];
    assert_eq!(shown["hand"]["id"], manual.as_str());
    assert_eq!(shown["hand"]["price"], 3.0);
    assert_eq!(shown["ibkr"]["id"], "0096.01");
    assert_eq!(shown["ibkr"]["price"], 2.95);
    assert_eq!(shown["ibkr"]["commission"], 0.65);
    assert!(
        (pv["shown"]["cash"].as_f64().unwrap() - 5.0).abs() < 1e-6,
        "{pv}"
    );
    let (_, v) = w.confirm("swap", json!({"confirm_id": id(&pv)})).await;
    assert_eq!(v["ok"], true, "{v}");
    let fills = w.store.option_fills(Mode::Paper, &r).unwrap();
    assert_eq!(fills.len(), 1);
    assert_eq!(fills[0].exec_id, "0096.01");
    assert!(w.halts().is_empty());
    let (_, v) = w
        .confirm("book-beside", json!({"confirm_id": id(&beside)}))
        .await;
    assert_eq!(v["ok"], false, "{v}");
    assert_eq!(v["read_again"], true, "{v}");
    assert_eq!(w.store.option_fills(Mode::Paper, &r).unwrap().len(), 1);
}

#[tokio::test]
async fn on_live_a_confirm_takes_the_proof_within_two_minutes() {
    let w = world();
    w.set_up().await;
    switch_live(&w).await;
    let v = w.preview("my-trade", json!({"con_id": CON})).await;
    assert_eq!(v["ok"], false, "{v}");
    assert!(v["said"].as_str().unwrap().contains("LOG IN LIVE"), "{v}");
    let live_port = live_up(&w);
    let r = "meopt-20261202-1-BUY";
    w.store
        .insert_option_order_with_own(
            &store::NewOptionOrder {
                strategy: "me".into(),
                mode: Mode::Live,
                version: "0123456789abcdef".into(),
                order_ref: r.into(),
                session_day: "2026-12-02".into(),
                contract: store::OptionContract {
                    con_id: CON as i64,
                    underlying: "SPY".into(),
                    expiry: "2026-12-18".into(),
                    strike: 600.0,
                    right: "C".into(),
                    multiplier: 100.0,
                    local_symbol: "SPY   261218C00600000".into(),
                    trading_class: "SPY".into(),
                },
                side: Side::Buy,
                contracts: 1.0,
                limit_price: 3.1,
            },
            None,
            "t",
        )
        .unwrap();
    let booked = w
        .store
        .record_option_fill(&store::OptionFill {
            mode: Mode::Live,
            order_ref: r.into(),
            exec_id: "0001.01".into(),
            con_id: CON as i64,
            side: Side::Buy,
            contracts: 1.0,
            price: 3.0,
            commission: 0.65,
            filled_at: "2026-12-02T15:00:00Z".into(),
        })
        .unwrap();
    assert_eq!(booked, store::OptionFillOutcome::Booked);
    live_port.hold(2.0);
    w.store
        .set_option_halt(
            "me",
            Mode::Live,
            Some(CON as i64),
            "option_mismatch",
            "IBKR 2, the book 1",
        )
        .unwrap();
    proof_steps(&w).await;
}

async fn switch_live(w: &World) {
    station_core::live_login::set(w.dir.path(), "someone_x", "a pass word 1").unwrap();
    let (_, v) = w
        .post(
            "/api/strategies/mode",
            json!({"strategy": "me", "mode": "live"}),
        )
        .await;
    let token = v["confirm"].as_str().unwrap_or_default().to_string();
    let (s, v) = w
        .post(
            "/api/strategies/mode",
            json!({"strategy": "me", "mode": "live", "confirm": token}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{v}");
}

fn live_up(w: &World) -> Arc<Port> {
    let settings = Settings::load(w.dir.path()).unwrap();
    let live_port = Arc::new(Port::default());
    *live_port.account.lock().unwrap() = Some("U7654321".into());
    let n = w.now.clone();
    let clock: engine::Clock = Arc::new(move || *n.lock().unwrap());
    let mut le = Engine::new(
        &settings,
        &station_core::LiveSwitch {
            mode: Mode::Live,
            mismatch: None,
        },
        w.store.clone(),
        live_port.clone(),
        Arc::new(FakeMessenger::new(1)),
        clock.clone(),
    )
    .unwrap();
    le.confirm_after = Duration::ZERO;
    let strategies = host::bot1_strategies(&settings).unwrap();
    let lh = host::Host::new(
        settings,
        Arc::new(le),
        strategies,
        Arc::new(FakeMessenger::new(1)),
        clock,
    )
    .unwrap();
    let me = Arc::new(lh.engine.claim("me").unwrap());
    *w.app.live.up.lock().unwrap() = Some((Arc::new(lh), me));
    live_port
}

#[tokio::test]
async fn limits_reads_the_books_own_modes_day_value() {
    let w = world();
    w.set_up().await;
    let row = json!({
        "underlying": "SPY", "expiry": "2026-12-18", "strike": 600.0, "right": "C",
        "root": "SPY", "side": "BUY_TO_OPEN", "contracts": 1, "limit": 3.1,
    });
    let (_, pv) = w.post("/api/ticket/option/preview", row).await;
    assert_eq!(pv["passed"], true, "{pv}");
    let (_, v) = w.call("GET", "/api/limits/options", None).await;
    let paper = v["value"].as_f64().unwrap_or_else(|| panic!("{v}"));
    assert!(paper > 0.0);
    switch_live(&w).await;
    let (_, v) = w.call("GET", "/api/limits/options", None).await;
    assert!(v["value"].is_null(), "{v}");
    assert!(
        v["value_words"]
            .as_str()
            .unwrap()
            .contains("the live Gateway is not logged in"),
        "{v}"
    );
    live_up(&w);
    let (_, v) = w.call("GET", "/api/limits/options", None).await;
    assert!(v["value"].is_null(), "live's own, not set yet: {v}");
    assert!(
        v["value_words"]
            .as_str()
            .unwrap()
            .contains("not set yet today"),
        "{v}"
    );
}

#[tokio::test]
async fn the_tickets_header_says_live_while_the_live_connection_starts() {
    let w = world();
    w.set_up().await;
    let row = json!({
        "underlying": "SPY", "expiry": "2026-12-18", "strike": 600.0, "right": "C",
        "root": "SPY", "side": "BUY_TO_OPEN", "contracts": 1, "limit": 3.1,
    });
    switch_live(&w).await;
    for (path, body) in [
        ("/api/ticket/option/preview", row),
        (
            "/api/ticket/option/cancel",
            json!({"order_ref": "meopt-20261202-1-BUY"}),
        ),
    ] {
        let (_, v) = w.post(path, body).await;
        assert_eq!(v["reason"], "live_gateway_starting", "{path}: {v}");
        assert_eq!(v["mode"], "live", "{path}: {v}");
        assert_eq!(v["words"], web::optionticket::LIVE_STARTING, "{path}");
        assert_ne!(v["sent"], true);
    }
    assert!(w.app.live.wanted_until.lock().unwrap().is_some());
}

#[tokio::test]
async fn a_stale_paper_option_send_neither_wakes_the_live_gateway_nor_places() {
    let w = world();
    w.set_up().await;
    let row = json!({
        "underlying": "SPY", "expiry": "2026-12-18", "strike": 600.0, "right": "C",
        "root": "SPY", "side": "BUY_TO_OPEN", "contracts": 1, "limit": 3.1,
    });
    let (_, pv) = w.post("/api/ticket/option/preview", row).await;
    assert_eq!(pv["passed"], true, "{pv}");
    assert_eq!(pv["mode"], "paper", "{pv}");
    switch_live(&w).await;
    engine::live_gateway::set_released(w.dir.path()).unwrap();
    w.app.live.release.store(true, SeqCst);
    assert!(w.app.live.wanted_until.lock().unwrap().is_none());
    let (_, v) = w
        .post(
            "/api/ticket/option/send",
            json!({"preview_id": pv["preview_id"]}),
        )
        .await;
    assert_eq!(v["preview_again"], true, "{v}");
    assert_ne!(v["sent"], true, "{v}");
    assert_eq!(
        v["detail"],
        "Your book is live now; the Preview was for paper: nothing is sent; preview again."
    );
    assert!(w.app.live.wanted_until.lock().unwrap().is_none());
    assert!(w.app.live.release.load(SeqCst));
    assert!(engine::live_gateway::released(w.dir.path()));
    assert!(w.port.open.lock().unwrap().is_empty());
}

#[test]
fn the_live_hold_is_renewed_while_an_option_order_works() {
    use web::optionticket::renewed_hold;
    let now = at(2, 10, 0);
    let held = Some(now + chrono::Duration::minutes(2));
    assert_eq!(
        renewed_hold(held, true, now),
        Some(now + chrono::Duration::minutes(30))
    );
    assert_eq!(renewed_hold(held, false, now), None, "nothing at work");
    assert_eq!(renewed_hold(None, true, now), None, "released or ended");
    assert_eq!(
        renewed_hold(Some(now - chrono::Duration::seconds(1)), true, now),
        None,
        "lapsed"
    );
    let late = at(2, 15, 55);
    assert_eq!(
        renewed_hold(Some(late + chrono::Duration::minutes(1)), true, late),
        Some(at(2, 16, 15)),
        "15 minutes after the close at most"
    );
    let after = at(2, 16, 14);
    assert_eq!(
        renewed_hold(Some(at(2, 16, 15)), true, after),
        None,
        "never past it"
    );
}

#[tokio::test]
async fn the_renewal_reads_the_live_orders_and_keeps_a_release() {
    let w = world();
    let soon = chrono::Utc::now() + chrono::Duration::minutes(1);
    *w.app.live.wanted_until.lock().unwrap() = Some(soon);
    w.app.renew_option_hold();
    assert_eq!(
        *w.app.live.wanted_until.lock().unwrap(),
        Some(soon),
        "no live order at work"
    );
    w.store
        .insert_option_order_with_own(
            &store::NewOptionOrder {
                strategy: "me".into(),
                mode: Mode::Live,
                version: "0123456789abcdef".into(),
                order_ref: "meopt-20261202-1-BUY".into(),
                session_day: "2026-12-02".into(),
                contract: store::OptionContract {
                    con_id: CON as i64,
                    underlying: "SPY".into(),
                    expiry: "2026-12-18".into(),
                    strike: 600.0,
                    right: "C".into(),
                    multiplier: 100.0,
                    local_symbol: "SPY   261218C00600000".into(),
                    trading_class: "SPY".into(),
                },
                side: Side::Buy,
                contracts: 1.0,
                limit_price: 3.1,
            },
            None,
            "t",
        )
        .unwrap();
    w.app
        .live
        .release
        .store(true, std::sync::atomic::Ordering::SeqCst);
    w.app.renew_option_hold();
    assert_eq!(*w.app.live.wanted_until.lock().unwrap(), Some(soon));
    assert!(
        w.app.live.release.load(std::sync::atomic::Ordering::SeqCst),
        "the release is kept"
    );
}

async fn proof_steps(w: &World) {
    let pv = w.preview("my-trade", json!({"con_id": CON})).await;
    assert_eq!(pv["ok"], true, "{pv}");
    assert_eq!(pv["need_proof"], true);
    assert_eq!(pv["mode"], "live");
    let c = id(&pv);
    let (_, v) = w.confirm("my-trade", json!({"confirm_id": c})).await;
    assert_eq!(v["need_proof"], true, "{v}");
    let (s, _) = w
        .confirm(
            "my-trade",
            json!({"confirm_id": c, "password": "not it at all 1"}),
        )
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    assert_eq!(w.own(Mode::Live), 0.0);
    let (_, v) = w
        .confirm("my-trade", json!({"confirm_id": c, "password": PASSWORD}))
        .await;
    assert_eq!(v["ok"], true, "{v}");
    assert_eq!(w.own(Mode::Live), 1.0);
    assert_eq!(w.own(Mode::Paper), 0.0, "paper's book is not touched");
    let pv = w.preview("undo", json!({})).await;
    assert_eq!(pv["ok"], true, "{pv}");
    w.app.age_hand_confirms(Duration::from_secs(121));
    let (_, v) = w
        .confirm("undo", json!({"confirm_id": id(&pv), "password": PASSWORD}))
        .await;
    assert_eq!(v["again"], true, "{v}");
    assert_eq!(w.own(Mode::Live), 1.0);
}

#[test]
fn only_the_screen_reaches_the_hand_functions() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut files = vec![];
    for d in ["station/src", "host/src", "strategies/src"] {
        for e in std::fs::read_dir(root.join(d)).unwrap().flatten() {
            if e.path().extension().is_some_and(|x| x == "rs") {
                files.push(e.path());
            }
        }
    }
    for f in [
        "claude_tools.rs",
        "askj_market.rs",
        "chat.rs",
        "scan.rs",
        "watches.rs",
        "looks.rs",
        "pack.rs",
        "research.rs",
    ] {
        files.push(root.join("web/src").join(f));
    }
    for f in files {
        let code: String = std::fs::read_to_string(&f)
            .unwrap()
            .lines()
            .filter(|l| !l.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n");
        for bad in [
            "optionhand",
            "/api/options/hand",
            "my_trade_option",
            "undo_option_adjustment",
            "book_missed_option_fill",
            "take_back_missed_option_fill",
            "option_checked",
            "swap_hand_fill",
            "book_beside_hand_fill",
            "take_out_hand_fill",
            "option_did_not_fill",
        ] {
            assert!(!code.contains(bad), "{} names {bad}", f.display());
        }
    }
}
